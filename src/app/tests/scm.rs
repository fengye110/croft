//! Source control: git status, staging, commits, branches, push and pull,
//! rebase, blame, the timeline and the commit graph.

use super::*;
use crate::widgets::source_control::KeyStop;

/// #857: Cmd+Shift+S and (when shift is reported) Ctrl+Shift+S jump to Source
/// Control from Explorer or a dirty Editor without saving, while Cmd+Shift+G
/// no longer jumps there and plain Ctrl+S still saves.
#[test]
fn source_control_jump_shortcuts_focus_panel_without_saving() {
    for c in ['s', 'S'] {
        let ctrl_shift = key(
            KeyCode::Char(c),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        assert!(is_source_control_jump_key(ctrl_shift));
        assert!(!is_save_key(ctrl_shift, true));
        let cmd_shift = key(KeyCode::Char(c), KeyModifiers::SUPER | KeyModifiers::SHIFT);
        assert!(is_source_control_jump_key(cmd_shift));
        assert!(!is_save_key(cmd_shift, false));
    }

    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("notes.txt");
    std::fs::write(&f, "on disk").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();

    // Old Cmd+Shift+G alias stays free; Cmd+Shift+S jumps from Explorer.
    press(
        &mut app,
        KeyCode::Char('G'),
        KeyModifiers::SUPER | KeyModifiers::SHIFT,
    );
    assert_ne!(app.sidebar_view, SidebarView::SourceControl);
    press(
        &mut app,
        KeyCode::Char('S'),
        KeyModifiers::SUPER | KeyModifiers::SHIFT,
    );
    assert_eq!(app.sidebar_view, SidebarView::SourceControl);
    assert!(matches!(app.focus, Pane::Tree));

    // From a dirty focused editor, Ctrl+Shift+S and Cmd+Shift+S jump without saving.
    app.set_sidebar_view(SidebarView::Explorer);
    app.kitty_keys = true;
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.editor.insert_str("edited ");
    assert!(app.editor.dirty);

    press(
        &mut app,
        KeyCode::Char('s'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(app.sidebar_view, SidebarView::SourceControl);
    assert!(matches!(app.focus, Pane::Tree));
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "on disk");

    app.set_sidebar_view(SidebarView::Explorer);
    app.focus_pane(Pane::Editor);
    press(
        &mut app,
        KeyCode::Char('s'),
        KeyModifiers::SUPER | KeyModifiers::SHIFT,
    );
    assert_eq!(app.sidebar_view, SidebarView::SourceControl);
    assert!(matches!(app.focus, Pane::Tree));

    // Plain Ctrl+S still saves from the editor.
    app.focus_pane(Pane::Editor);
    press(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(
        std::fs::read_to_string(&f).unwrap().trim_end(),
        "edited on disk"
    );
}

/// Inactive split groups render their editors, so their git gutters paint from
/// whatever baseline they hold. `sync_git_gutters` fetched baselines for the
/// ACTIVE group only, so a tab in the other pane painted bars against nothing
/// (or, after a commit, against a baseline that HEAD had moved past) and never
/// self-corrected: focusing it makes `git_baseline_for == path`, so the fetch
/// is skipped from then on.
#[test]
fn git_gutter_baselines_are_fetched_for_inactive_split_groups() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init_with_identity(root);
    let f = root.join("seed.txt");
    std::fs::write(&f, "one\ntwo\n").unwrap();
    for args in [vec!["add", "."], vec!["commit", "-m", "init", "--quiet"]] {
        let _ = git_succeeds(root, &args);
    }

    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.split_editor(); // both groups now hold seed.txt; right is focused
    app.sync_git_gutters();

    let inactive_baselines: Vec<Option<std::path::PathBuf>> = app
        .editor_layout
        .inactive_groups()
        .flat_map(|g| g.editors.iter())
        .filter(|e| e.path.as_deref() == Some(f.as_path()))
        .map(|e| e.git_baseline_for.clone())
        .collect();
    assert!(
        !inactive_baselines.is_empty(),
        "the inactive group holds a tab on seed.txt"
    );
    for baseline in inactive_baselines {
        assert_eq!(
            baseline.as_deref(),
            Some(f.as_path()),
            "a tab in an inactive split group needs its git baseline too"
        );
    }
}

/// #3125 review: a tab on a file outside any repository must still get BOTH
/// gutter markers (HEAD and index). Skipping it instead leaves the "nothing
/// is stale" idle pass permanently false, and every tick re-reads HEAD and
/// the index for the repo tabs beside it.
#[test]
fn a_file_outside_any_repo_still_gets_both_gutter_markers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init_with_identity(root);
    let f = root.join("seed.txt");
    std::fs::write(&f, "one\ntwo\n").unwrap();
    for args in [vec!["add", "."], vec!["commit", "-m", "init", "--quiet"]] {
        let _ = git_succeeds(root, &args);
    }
    let loose = tempfile::tempdir().unwrap();
    let outside = loose.path().join("loose.txt");
    std::fs::write(&outside, "x\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.editor.open_pinned(&outside).unwrap();
    app.sync_git_gutters();
    let tab = app
        .editor
        .iter_tabs()
        .find(|e| e.path.as_deref() == Some(outside.as_path()))
        .expect("the loose file is open");
    assert_eq!(
        tab.git_baseline_for.as_deref(),
        Some(outside.as_path()),
        "the HEAD marker must update even with no repo, or the idle pass never holds"
    );
    assert_eq!(
        tab.git_index_for.as_deref(),
        Some(outside.as_path()),
        "the index marker likewise"
    );
    assert_eq!(tab.git_head_lines, None);
    assert_eq!(tab.git_index_lines, None);
}

/// Round 7 review: an external `git add` moves the porcelain from " M" to
/// "M " while the GitStatus summary stays equal — one change, a Modified
/// decoration, both times — so the status drain reports no change. The
/// index marker must still drop on the reply's ARRIVAL, or the staged
/// line keeps its vivid unstaged bar until someone opens Source Control.
#[test]
fn external_git_add_flips_the_gutter_bar_even_with_an_equal_status_summary() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("letters.txt");
    std::fs::write(&f, "A\nB\nC\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    // Unstaged edit: the vivid bar sits on the edited line (row 1).
    std::fs::write(&f, "A\nB2\nC\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    assert!(
        matches!(
            app.editor.current_git_mark_at(1),
            Some(crate::widgets::editor::GitMark::Modified { staged: false })
        ),
        "the fixture must put the unstaged bar on the edited line"
    );
    // Let the worker's seeded first reply land — it CHANGES the summary
    // (empty to one modified) and so drops the markers even under the
    // old gate.
    crate::test_budget::await_spawned(
        std::time::Duration::from_secs(5),
        "the first status reply",
        || {
            run_git_ticks(&mut app);
            app.git.reported()
        },
    );
    // Re-arm the markers on the pre-add content: after this the only
    // invalidation left that can flip the bar is the reply the external
    // add provokes, and that one is equal-summary.
    app.sync_git_gutters();
    assert!(
        matches!(
            app.editor.current_git_mark_at(1),
            Some(crate::widgets::editor::GitMark::Modified { staged: false })
        ),
        "the first reply must not have staged anything"
    );
    // Prime the git-state stamps on the pre-add state: the first call for
    // a repo only takes stamps (#2577), and the external add must land
    // after them for the watcher's poll to notice it.
    app.git.refresh_if_git_moved(false);
    // Stage outside croft: the porcelain moves, the summary does not.
    git_ok(root, &["add", "letters.txt"]);
    let before = app.git.status().clone();
    crate::test_budget::await_spawned(
        std::time::Duration::from_secs(5),
        "the staged bar through the equal-summary reply",
        || {
            run_git_ticks(&mut app);
            std::thread::sleep(std::time::Duration::from_millis(10));
            app.sync_git_gutters();
            matches!(
                app.editor.current_git_mark_at(1),
                Some(crate::widgets::editor::GitMark::Modified { staged: true })
            )
        },
    );
    assert_eq!(
        app.git.status(),
        &before,
        "the premise of the scenario: the summary stayed equal across the \
        add, so no drain reported a change"
    );
}

/// #2860: Source Control's change-list scrollbar jumps on track click and
/// drags smoothly to the top, and clicking a change row below a stale
/// `tree.last_area` still selects it.
#[test]
fn change_list_click_below_stale_tree_and_scrollbar_drag() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crossterm::event::{MouseButton, MouseEventKind};
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.show_tree = true;
    app.tree.last_area = Rect {
        x: 4,
        y: 1,
        width: 30,
        height: 6,
    };
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.status.in_repo = true;
    app.source_control.status.branch = Some("main".into());
    app.source_control.entries = (0..80)
        .map(|i| ChangeEntry {
            path: format!("file{i:02}.py"),
            kind: ChangeKind::Untracked,
            ..Default::default()
        })
        .collect();
    draw(&mut app, 80, 30);

    // Scrollbar click-jump and thumb drag.
    let bar = app.source_control.last_scrollbar;
    assert!(bar.width > 0 && bar.height > 2);
    assert_eq!(app.source_control.scroll, 0);
    let foot = bar.y + bar.height - 1;
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), bar.x, foot));
    draw(&mut app, 80, 30);
    assert!(
        app.source_control.scroll > 20,
        "press on scrollbar foot must jump down, got {}",
        app.source_control.scroll
    );
    app.handle_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), bar.x, bar.y));
    draw(&mut app, 80, 30);
    assert_eq!(app.source_control.scroll, 0);
    app.handle_mouse(mouse(MouseEventKind::Up(MouseButton::Left), bar.x, bar.y));

    // Clicking an entry below the stale tree.last_area still selects it.
    let stale_bottom = app.tree.last_area.y + app.tree.last_area.height;
    let list_area = app.source_control.last_list_area;
    assert!(list_area.y + list_area.height > stale_bottom);
    let target_row = (stale_bottom..list_area.y + list_area.height)
        .find(|y| app.source_control.entry_at_y(*y).is_some())
        .expect("at least one entry renders below the stale tree band");
    left_click(&mut app, list_area.x + 4, target_row);
    assert!(app.source_control.selected_change.is_some());
}

/// Clicking a modified entry opens a diff against HEAD, and clicking a deleted
/// entry opens a unified diff showing every HEAD line as removed.
#[test]
fn opening_modified_and_deleted_scm_entries_shows_expected_diffs() {
    use crate::git::{ChangeEntry, ChangeKind};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init(root);
    let _ = git_succeeds(root, &["config", "user.email", "t@t"]);
    let _ = git_succeeds(root, &["config", "user.name", "t"]);
    std::fs::write(root.join("a.py"), b"print(1)\n").unwrap();
    std::fs::write(root.join("doomed.txt"), b"alpha\nbeta\ngamma\n").unwrap();
    let _ = git_succeeds(root, &["add", "."]);
    let _ = git_succeeds(root, &["commit", "-q", "-m", "seed"]);
    std::fs::write(root.join("a.py"), b"print(2)\n").unwrap();
    std::fs::remove_file(root.join("doomed.txt")).unwrap();

    let mut app = App::new(root.to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.entries = vec![
        ChangeEntry {
            path: "a.py".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "doomed.txt".into(),
            kind: ChangeKind::Deleted,
            ..Default::default()
        },
    ];

    app.open_source_control_entry(0);
    assert!(app.editor.diff.is_some(), "modified entry opens a diff");

    app.open_source_control_entry(1);
    let diff = app
        .editor
        .diff
        .as_ref()
        .expect("deleted entry opens a diff tab");
    assert!(diff.unified);
    assert_eq!(diff.left_lines, vec!["alpha", "beta", "gamma"]);
    assert!(
        diff.rows
            .iter()
            .all(|r| matches!(r, crate::diff::DiffRow::Removed { .. })),
        "every row of a deleted file diff must be Removed"
    );
}

/// next/previous change 跨 CHANGES 差异文件：文件内逐个 hunk 前进，到达
/// 当前文件末尾后再 next 切到 CHANGES 下一个差异文件（停在它的第一个
/// hunk）；到达开头后再 prev 切到上一个差异文件的最后一个 hunk；首尾不动
/// 且跳过 UNTRACKED 之类的非差异条目。
#[test]
fn diff_change_navigation_switches_adjacent_changes_files_and_stops_at_ends() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crate::widgets::command_palette::Command;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init(root);
    let _ = git_succeeds(root, &["config", "user.email", "t@t"]);
    let _ = git_succeeds(root, &["config", "user.name", "t"]);
    for name in ["alpha.txt", "beta.txt", "gamma.txt"] {
        let text: String = (1..=20).map(|i| format!("{name} line {i:02}\n")).collect();
        std::fs::write(root.join(name), text).unwrap();
    }
    std::fs::write(root.join("gone.txt"), "gone1\ngone2\ngone3\n").unwrap();
    let _ = git_succeeds(root, &["add", "."]);
    let _ = git_succeeds(root, &["commit", "-q", "-m", "seed"]);
    for name in ["alpha.txt", "beta.txt", "gamma.txt"] {
        let mut lines: Vec<String> = (1..=20).map(|i| format!("{name} line {i:02}")).collect();
        lines[2] = format!("{name} EDITED 03");
        lines[14] = format!("{name} EDITED 15");
        std::fs::write(root.join(name), lines.join("\n") + "\n").unwrap();
    }
    std::fs::remove_file(root.join("gone.txt")).unwrap();
    std::fs::write(root.join("untracked.txt"), "new file\n").unwrap();

    let mut app = App::new(root.to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.entries = vec![
        ChangeEntry {
            path: "gone.txt".into(),
            kind: ChangeKind::Deleted,
            ..Default::default()
        },
        ChangeEntry {
            path: "alpha.txt".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "beta.txt".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "gamma.txt".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "untracked.txt".into(),
            kind: ChangeKind::Untracked,
            ..Default::default()
        },
    ];

    let pos = |app: &App| {
        let d = app.editor.diff.as_ref().expect("diff open");
        d.hunk_position_at(d.action_row())
    };
    let file = |app: &App| {
        let d = app.editor.diff.as_ref().expect("diff open");
        match &d.source {
            crate::widgets::diff::DiffSource::HeadVsWorking { rel, .. } => rel.clone(),
            crate::widgets::diff::DiffSource::Static => d.left_path.display().to_string(),
            other => panic!("unexpected diff source {other:?}"),
        }
    };
    let next =
        |app: &mut App| app.run_command(Command::from_id("next_change").expect("next_change id"));
    let prev = |app: &mut App| {
        app.run_command(Command::from_id("previous_change").expect("previous_change id"))
    };

    // 打开 deleted diff（gone.txt）：唯一 hunk 1/1；再 next 进入 alpha 1/2。
    app.open_source_control_entry(0);
    assert_eq!(file(&app), "gone.txt");
    assert_eq!(pos(&app), (1, 1));
    next(&mut app);
    assert_eq!(file(&app), "alpha.txt");
    assert_eq!(pos(&app), (1, 2));
    assert_eq!(
        app.source_control.selected_change,
        Some(1),
        "跨文件后 CHANGES 选中行应同步"
    );

    // 文件内 hunk 前进与跨文件：alpha 2/2 → beta 1/2 → beta 2/2 → gamma 1/2
    // → gamma 2/2。
    next(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("alpha.txt"), (2, 2)));
    next(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("beta.txt"), (1, 2)));
    assert_eq!(app.source_control.selected_change, Some(2));
    next(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("beta.txt"), (2, 2)));
    next(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("gamma.txt"), (1, 2)));
    assert_eq!(app.source_control.selected_change, Some(3));
    next(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("gamma.txt"), (2, 2)));

    // 最后一个差异文件末尾再 next：跳过 untracked、不回绕，停在原位。
    next(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("gamma.txt"), (2, 2)));
    assert_eq!(app.source_control.selected_change, Some(3));

    // 反向：gamma 2/2 → 1/2 → beta 2/2（上一文件最后一个 hunk）→ beta 1/2
    // → alpha 2/2 → alpha 1/2 → gone 1/1（Deleted 上一个差异文件）→ 不动。
    prev(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("gamma.txt"), (1, 2)));
    prev(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("beta.txt"), (2, 2)));
    assert_eq!(app.source_control.selected_change, Some(2));
    prev(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("beta.txt"), (1, 2)));
    prev(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("alpha.txt"), (2, 2)));
    assert_eq!(app.source_control.selected_change, Some(1));
    prev(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("alpha.txt"), (1, 2)));
    prev(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("gone.txt"), (1, 1)));
    assert_eq!(app.source_control.selected_change, Some(0));
    prev(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("gone.txt"), (1, 1)));
    assert_eq!(app.source_control.selected_change, Some(0));
}

/// 非 CHANGES 单文件 diff（如两文件比较）在首/尾 hunk 后不再回绕，也不
/// 会去切换 CHANGES 文件：停在当前 hunk。
#[test]
fn diff_change_navigation_does_not_wrap_outside_changes_files() {
    use crate::widgets::command_palette::Command;

    let tmp = tempfile::tempdir().unwrap();
    let left = tmp.path().join("left.txt");
    let right = tmp.path().join("right.txt");
    let original: Vec<String> = (1..=20).map(|i| format!("line{i}")).collect();
    let mut changed = original.clone();
    changed[2] = "CHANGED3".into();
    changed[14] = "CHANGED15".into();
    std::fs::write(&left, original.join("\n") + "\n").unwrap();
    std::fs::write(&right, changed.join("\n") + "\n").unwrap();

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&left, &right).unwrap();
    {
        let d = app.editor.diff.as_mut().expect("diff open");
        let first = d.first_change_row().expect("first hunk");
        d.jump_to_change_row(first);
    }
    let pos = |app: &App| {
        let d = app.editor.diff.as_ref().expect("diff open");
        d.hunk_position_at(d.action_row())
    };
    let next =
        |app: &mut App| app.run_command(Command::from_id("next_change").expect("next_change id"));
    let prev = |app: &mut App| {
        app.run_command(Command::from_id("previous_change").expect("previous_change id"))
    };
    assert_eq!(pos(&app), (1, 2));
    next(&mut app);
    assert_eq!(pos(&app), (2, 2));
    next(&mut app);
    assert_eq!(pos(&app), (2, 2), "非 CHANGES diff 末尾不回绕");
    prev(&mut app);
    assert_eq!(pos(&app), (1, 2));
    prev(&mut app);
    assert_eq!(pos(&app), (1, 2), "非 CHANGES diff 开头不回绕");
}

/// `logical_entry_order` 按 section 顺序（Conflicts/Staged/Changes/Untracked）
/// 排列条目，不受 section 折叠影响。
#[test]
fn logical_entry_order_sorts_sections_and_ignores_folding() {
    use crate::git::{ChangeEntry, ChangeKind, ChangeSection};
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.source_control.entries = vec![
        ChangeEntry {
            path: "u.txt".into(),
            kind: ChangeKind::Untracked,
            ..Default::default()
        },
        ChangeEntry {
            path: "c.txt".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "s.txt".into(),
            kind: ChangeKind::StagedModified,
            ..Default::default()
        },
        ChangeEntry {
            path: "x.txt".into(),
            kind: ChangeKind::Conflicted,
            ..Default::default()
        },
    ];
    assert_eq!(app.source_control.logical_entry_order(), vec![3, 2, 1, 0]);
    app.source_control.collapse_section(ChangeSection::Staged);
    assert_eq!(
        app.source_control.logical_entry_order(),
        vec![3, 2, 1, 0],
        "section 折叠不影响逻辑顺序"
    );
}

/// StagedModified / StagedDeleted 同样参与跨文件导航；StagedAdded 与
/// Untracked 这类不能做 diff hunk 导航的条目被跳过。
#[test]
fn diff_change_navigation_handles_staged_entries_and_skips_non_diff_entries() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crate::widgets::command_palette::Command;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init_with_identity(root);
    for name in ["staged.txt", "deleted.txt", "plain.txt"] {
        let text: String = (1..=20).map(|i| format!("{name} line {i:02}\n")).collect();
        std::fs::write(root.join(name), text).unwrap();
    }
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-q", "-m", "seed"]);
    for name in ["staged.txt", "plain.txt"] {
        let mut lines: Vec<String> = (1..=20).map(|i| format!("{name} line {i:02}")).collect();
        lines[2] = format!("{name} EDITED 03");
        lines[14] = format!("{name} EDITED 15");
        std::fs::write(root.join(name), lines.join("\n") + "\n").unwrap();
    }
    std::fs::remove_file(root.join("deleted.txt")).unwrap();
    std::fs::write(root.join("untracked.txt"), "new file\n").unwrap();

    let mut app = App::new(root.to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.entries = vec![
        ChangeEntry {
            path: "staged.txt".into(),
            kind: ChangeKind::StagedModified,
            ..Default::default()
        },
        ChangeEntry {
            path: "added.txt".into(),
            kind: ChangeKind::StagedAdded,
            ..Default::default()
        },
        ChangeEntry {
            path: "deleted.txt".into(),
            kind: ChangeKind::StagedDeleted,
            ..Default::default()
        },
        ChangeEntry {
            path: "plain.txt".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "untracked.txt".into(),
            kind: ChangeKind::Untracked,
            ..Default::default()
        },
    ];

    let pos = |app: &App| {
        let d = app.editor.diff.as_ref().expect("diff open");
        d.hunk_position_at(d.action_row())
    };
    let file = |app: &App| {
        let d = app.editor.diff.as_ref().expect("diff open");
        match &d.source {
            crate::widgets::diff::DiffSource::HeadVsWorking { rel, .. } => rel.clone(),
            crate::widgets::diff::DiffSource::Static => d.left_path.display().to_string(),
            other => panic!("unexpected diff source {other:?}"),
        }
    };
    let next =
        |app: &mut App| app.run_command(Command::from_id("next_change").expect("next_change id"));
    let prev = |app: &mut App| {
        app.run_command(Command::from_id("previous_change").expect("previous_change id"))
    };

    app.open_source_control_entry(0);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("staged.txt"), (1, 2))
    );
    next(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("staged.txt"), (2, 2))
    );
    // 跨文件时跳过 StagedAdded 的 added.txt，进入 StagedDeleted 的 deleted.txt。
    next(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("deleted.txt"), (1, 1))
    );
    assert_eq!(app.source_control.selected_change, Some(2));
    next(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("plain.txt"), (1, 2)));
    assert_eq!(app.source_control.selected_change, Some(3));
    next(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("plain.txt"), (2, 2)));
    // 尾部跳过 Untracked，不回绕。
    next(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("plain.txt"), (2, 2)));
    assert_eq!(app.source_control.selected_change, Some(3));

    prev(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("plain.txt"), (1, 2)));
    // 反向跨文件同样跳过 added.txt，回到 deleted.txt 的唯一 hunk。
    prev(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("deleted.txt"), (1, 1))
    );
    assert_eq!(app.source_control.selected_change, Some(2));
    prev(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("staged.txt"), (2, 2))
    );
    assert_eq!(app.source_control.selected_change, Some(0));
    prev(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("staged.txt"), (1, 2))
    );
    prev(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("staged.txt"), (1, 2))
    );
    assert_eq!(app.source_control.selected_change, Some(0));
}

/// 子模块条目（gitlink）不能做 hunk 导航，跨文件时跳过它；历史详情态下
/// 打开的非详情文件 diff（此处是工作区 HEAD↔工作区 diff）也不跨文件。
#[test]
fn diff_change_navigation_skips_submodules_and_pauses_in_history_detail() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crate::widgets::command_palette::Command;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init_with_identity(root);
    for name in ["first.txt", "second.txt"] {
        let text: String = (1..=20).map(|i| format!("{name} line {i:02}\n")).collect();
        std::fs::write(root.join(name), text).unwrap();
    }
    // 非 UTF-8 内容：删除后 read_file_at_head 返回 Err，无法打开删除 diff。
    std::fs::write(root.join("binary.bin"), [0xffu8, 0xfe, 0x00, 0x01]).unwrap();
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-q", "-m", "seed"]);
    let head = git_ok(root, &["rev-parse", "HEAD"]);
    std::fs::remove_file(root.join("binary.bin")).unwrap();
    assert!(crate::git::read_file_at_head(root, "binary.bin").is_err());
    // 在索引里登记两个 gitlink 条目，is_submodule 通过 160000 识别它们；
    // 其中 subgone 代表已删除的子模块条目。
    for name in ["sub", "subgone"] {
        git_ok(
            root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{head},{name}"),
            ],
        );
        assert!(crate::git::is_submodule(root, name));
    }
    for name in ["first.txt", "second.txt"] {
        let mut lines: Vec<String> = (1..=20).map(|i| format!("{name} line {i:02}")).collect();
        lines[2] = format!("{name} EDITED 03");
        lines[14] = format!("{name} EDITED 15");
        std::fs::write(root.join(name), lines.join("\n") + "\n").unwrap();
    }

    let mut app = App::new(root.to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.entries = vec![
        ChangeEntry {
            path: "first.txt".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "sub".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "subgone".into(),
            kind: ChangeKind::Deleted,
            ..Default::default()
        },
        ChangeEntry {
            path: "binary.bin".into(),
            kind: ChangeKind::Deleted,
            ..Default::default()
        },
        ChangeEntry {
            path: "second.txt".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
    ];

    let pos = |app: &App| {
        let d = app.editor.diff.as_ref().expect("diff open");
        d.hunk_position_at(d.action_row())
    };
    let file = |app: &App| {
        let d = app.editor.diff.as_ref().expect("diff open");
        match &d.source {
            crate::widgets::diff::DiffSource::HeadVsWorking { rel, .. } => rel.clone(),
            other => panic!("unexpected diff source {other:?}"),
        }
    };
    let next =
        |app: &mut App| app.run_command(Command::from_id("next_change").expect("next_change id"));
    let prev = |app: &mut App| {
        app.run_command(Command::from_id("previous_change").expect("previous_change id"))
    };

    app.open_source_control_entry(0);
    next(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("first.txt"), (2, 2)));
    // 跳过子模块 sub / 已删除子模块 subgone / 非 UTF-8 删除文件 binary.bin，
    // 进入 second.txt 第一个 hunk。
    next(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("second.txt"), (1, 2))
    );
    assert_eq!(app.source_control.selected_change, Some(4));
    assert!(
        !app.status.contains("git show HEAD failed"),
        "跳过无法打开的删除文件后不应残留错误提示：{}",
        app.status
    );
    prev(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("first.txt"), (2, 2)));
    assert_eq!(app.source_control.selected_change, Some(0));
    assert!(
        !app.status.contains("git show HEAD failed"),
        "反向跳过无法打开的删除文件后不应残留错误提示：{}",
        app.status
    );

    // 历史详情态：即使当前位置还有相邻差异文件也不跨过去。
    app.source_control.detail = Some(crate::widgets::source_control::CommitDetail {
        root: root.to_path_buf(),
        mode: crate::widgets::source_control::CommitDetailMode::Single {
            hash: head.clone(),
            short: head[..7].to_string(),
        },
        messages: Vec::new(),
        meta: None,
        entries: Vec::new(),
    });
    next(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("first.txt"), (2, 2)),
        "非详情文件 diff 在历史详情态下不跨文件"
    );
    assert_eq!(app.source_control.selected_change, Some(0));
}

/// 同一路径同时有 staged 与 unstaged 两条 entry 时，二者打开的是同一份
/// HEAD↔工作区 diff：跨文件时跳过同路径的另一条，避免画面原地打转。
#[test]
fn diff_change_navigation_skips_same_path_duplicate_entries() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crate::widgets::command_palette::Command;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init_with_identity(root);
    for name in ["shared.txt", "other.txt"] {
        let text: String = (1..=20).map(|i| format!("{name} line {i:02}\n")).collect();
        std::fs::write(root.join(name), text).unwrap();
    }
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-q", "-m", "seed"]);
    for name in ["shared.txt", "other.txt"] {
        let mut lines: Vec<String> = (1..=20).map(|i| format!("{name} line {i:02}")).collect();
        lines[2] = format!("{name} EDITED 03");
        lines[14] = format!("{name} EDITED 15");
        std::fs::write(root.join(name), lines.join("\n") + "\n").unwrap();
    }

    let mut app = App::new(root.to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.entries = vec![
        ChangeEntry {
            path: "shared.txt".into(),
            kind: ChangeKind::StagedModified,
            ..Default::default()
        },
        ChangeEntry {
            path: "shared.txt".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "other.txt".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
    ];

    let pos = |app: &App| {
        let d = app.editor.diff.as_ref().expect("diff open");
        d.hunk_position_at(d.action_row())
    };
    let file = |app: &App| {
        let d = app.editor.diff.as_ref().expect("diff open");
        match &d.source {
            crate::widgets::diff::DiffSource::HeadVsWorking { rel, .. } => rel.clone(),
            other => panic!("unexpected diff source {other:?}"),
        }
    };
    let next =
        |app: &mut App| app.run_command(Command::from_id("next_change").expect("next_change id"));
    let prev = |app: &mut App| {
        app.run_command(Command::from_id("previous_change").expect("previous_change id"))
    };

    app.open_source_control_entry(0);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("shared.txt"), (1, 2))
    );
    next(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("shared.txt"), (2, 2))
    );
    // 跳过同路径的 Modified shared.txt，直接进入 other.txt 第一个 hunk。
    next(&mut app);
    assert_eq!((file(&app), pos(&app)), (String::from("other.txt"), (1, 2)));
    assert_eq!(app.source_control.selected_change, Some(2));

    // 反向跨文件回到列表里紧邻的 shared.txt（Changes 条目）最后一个 hunk。
    prev(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("shared.txt"), (2, 2))
    );
    assert_eq!(app.source_control.selected_change, Some(1));
    prev(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("shared.txt"), (1, 2))
    );
    // 起点再反向：前一条是同路径的 StagedModified shared.txt，跳过并停在原地。
    prev(&mut app);
    assert_eq!(
        (file(&app), pos(&app)),
        (String::from("shared.txt"), (1, 2))
    );
    assert_eq!(app.source_control.selected_change, Some(1));
}

/// 历史详情态（commit 详情 CHANGES）同样支持 next/prev change 跨文件：
/// 当前详情 diff 到末尾切到下一个详情文件的首个 hunk，到开头切到上一个
/// 详情文件的最后一个 hunk；详情首尾不动。
#[test]
fn diff_change_navigation_switches_adjacent_history_detail_files() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crate::widgets::command_palette::Command;
    use crate::widgets::source_control::{CommitDetail, CommitDetailMode};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init_with_identity(root);
    for name in ["detail_a.txt", "detail_b.txt"] {
        let text: String = (1..=20).map(|i| format!("{name} line {i:02}\n")).collect();
        std::fs::write(root.join(name), text).unwrap();
    }
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-q", "-m", "BASE"]);
    for name in ["detail_a.txt", "detail_b.txt"] {
        let mut lines: Vec<String> = (1..=20).map(|i| format!("{name} line {i:02}")).collect();
        lines[2] = format!("{name} EDITED 03");
        lines[14] = format!("{name} EDITED 15");
        std::fs::write(root.join(name), lines.join("\n") + "\n").unwrap();
    }
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-q", "-m", "DETAIL"]);
    let hash = git_ok(root, &["rev-parse", "HEAD"]);
    let short = hash[..7].to_string();
    let parent_short = git_ok(root, &["rev-parse", "--short", "HEAD^1"]);

    let mut app = App::new(root.to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.set_detail(CommitDetail {
        root: root.to_path_buf(),
        mode: CommitDetailMode::Single {
            hash: hash.clone(),
            short: short.clone(),
        },
        messages: Vec::new(),
        meta: None,
        entries: vec![
            ChangeEntry {
                path: "detail_a.txt".into(),
                kind: ChangeKind::CommittedModified,
                ..Default::default()
            },
            ChangeEntry {
                path: "detail_b.txt".into(),
                kind: ChangeKind::CommittedModified,
                ..Default::default()
            },
        ],
    });

    let pos = |app: &App| {
        let d = app.editor.diff.as_ref().expect("diff open");
        d.hunk_position_at(d.action_row())
    };
    let label = |app: &App| {
        app.editor
            .diff
            .as_ref()
            .expect("diff open")
            .left_path
            .display()
            .to_string()
    };
    let next =
        |app: &mut App| app.run_command(Command::from_id("next_change").expect("next_change id"));
    let prev = |app: &mut App| {
        app.run_command(Command::from_id("previous_change").expect("previous_change id"))
    };

    // 打开详情第一个文件；普通点击不定位，手动放到最后一个 hunk。
    app.open_source_control_entry(0);
    finish_git_view(&mut app, "the first detail file diff");
    assert_eq!(label(&app), format!("detail_a.txt @ {short}"));
    {
        let d = app.editor.diff.as_ref().expect("diff open");
        let expected_left = format!("detail_a.txt @ {parent_short}");
        let expected_right = format!("detail_a.txt @ {short}");
        assert_eq!(d.left_title.as_deref(), Some(expected_left.as_str()));
        assert_eq!(d.right_title.as_deref(), Some(expected_right.as_str()));
    }
    assert_eq!(app.source_control.detail_selected, Some(0));
    let last = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .hunk_starts()
        .last()
        .copied()
        .expect("two hunks");
    app.editor.diff.as_mut().unwrap().jump_to_change_row(last);
    assert_eq!(pos(&app), (2, 2));

    // 末尾 next：切到下一个详情文件 detail_b，停在首个 hunk。
    next(&mut app);
    finish_git_view(&mut app, "the second detail file diff");
    assert_eq!(label(&app), format!("detail_b.txt @ {short}"));
    assert_eq!(pos(&app), (1, 2));
    assert_eq!(app.source_control.detail_selected, Some(1));

    // 开头 prev：切回详情上一个文件 detail_a，停在最后一个 hunk。
    prev(&mut app);
    finish_git_view(&mut app, "the previous detail file diff");
    assert_eq!(label(&app), format!("detail_a.txt @ {short}"));
    assert_eq!(pos(&app), (2, 2));
    assert_eq!(app.source_control.detail_selected, Some(0));

    // 详情最后一个文件的最后一个 hunk 再 next：无相邻文件，不发起加载、
    // 也不移动。
    next(&mut app);
    finish_git_view(&mut app, "the second detail file diff again");
    assert_eq!(label(&app), format!("detail_b.txt @ {short}"));
    assert_eq!(pos(&app), (1, 2));
    next(&mut app);
    assert_eq!(pos(&app), (2, 2));
    next(&mut app);
    assert!(app.git_view_job.is_none(), "详情末尾不应发起新的加载");
    assert_eq!(pos(&app), (2, 2));
    assert_eq!(app.source_control.detail_selected, Some(1));

    // 详情首个文件的第一个 hunk 再 prev：无相邻文件，不移动。
    prev(&mut app);
    assert_eq!(pos(&app), (1, 2));
    prev(&mut app);
    finish_git_view(&mut app, "the first detail file diff again");
    assert_eq!(label(&app), format!("detail_a.txt @ {short}"));
    assert_eq!(pos(&app), (2, 2));
    prev(&mut app);
    assert_eq!(pos(&app), (1, 2));
    prev(&mut app);
    assert!(app.git_view_job.is_none(), "详情开头不应发起新的加载");
    assert_eq!(pos(&app), (1, 2));
    assert_eq!(app.source_control.detail_selected, Some(0));
}

/// 历史详情打开重命名文件 diff：左侧标题用旧路径，右侧标题用新路径，
/// 两侧各自带对应 commit 短 hash。
#[test]
fn commit_detail_renamed_file_diff_titles_use_old_and_new_paths() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crate::widgets::source_control::{CommitDetail, CommitDetailMode};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init_with_identity(root);
    std::fs::write(root.join("old_name.txt"), "alpha\nbeta\n").unwrap();
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-q", "-m", "BASE"]);
    git_ok(root, &["mv", "old_name.txt", "new_name.txt"]);
    git_ok(root, &["commit", "-q", "-m", "RENAME"]);
    let hash = git_ok(root, &["rev-parse", "HEAD"]);
    let short = hash[..7].to_string();
    let parent_short = git_ok(root, &["rev-parse", "--short", "HEAD^1"]);

    let mut app = App::new(root.to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.set_detail(CommitDetail {
        root: root.to_path_buf(),
        mode: CommitDetailMode::Single {
            hash: hash.clone(),
            short: short.clone(),
        },
        messages: Vec::new(),
        meta: None,
        entries: vec![ChangeEntry {
            path: "new_name.txt".into(),
            old_path: Some("old_name.txt".into()),
            kind: ChangeKind::CommittedRenamed,
            ..Default::default()
        }],
    });
    app.open_source_control_entry(0);
    finish_git_view(&mut app, "the renamed detail file diff");
    let diff = app.editor.diff.as_ref().expect("renamed diff open");
    let expected_left = format!("old_name.txt @ {parent_short}");
    let expected_right = format!("new_name.txt @ {short}");
    assert_eq!(diff.left_title.as_deref(), Some(expected_left.as_str()));
    assert_eq!(diff.right_title.as_deref(), Some(expected_right.as_str()));
}

/// 根提交没有父版本：历史详情单文件 diff 左侧标题显示 `/dev/null`，
/// 右侧显示该根提交的短 hash。
#[test]
fn commit_detail_root_commit_diff_left_title_is_dev_null() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crate::widgets::source_control::{CommitDetail, CommitDetailMode};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init_with_identity(root);
    std::fs::create_dir_all(root.join("src/deep")).unwrap();
    std::fs::write(root.join("src/deep/root.txt"), "alpha\n").unwrap();
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-q", "-m", "ROOT"]);
    let hash = git_ok(root, &["rev-parse", "HEAD"]);
    let short = hash[..7].to_string();

    let mut app = App::new(root.to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.set_detail(CommitDetail {
        root: root.to_path_buf(),
        mode: CommitDetailMode::Single {
            hash: hash.clone(),
            short: short.clone(),
        },
        messages: Vec::new(),
        meta: None,
        entries: vec![ChangeEntry {
            path: "src/deep/root.txt".into(),
            kind: ChangeKind::CommittedAdded,
            ..Default::default()
        }],
    });
    app.open_source_control_entry(0);
    finish_git_view(&mut app, "the root commit file diff");
    let diff = app.editor.diff.as_ref().expect("root diff open");
    assert_eq!(
        diff.left_title.as_deref(),
        Some("root.txt @ /dev/null"),
        "深层路径标题只显示文件名，避免把 commit 号挤出标题栏"
    );
    let right = format!("root.txt @ {short}");
    assert_eq!(diff.right_title.as_deref(), Some(right.as_str()));
}

/// Shared ritual for the hunk-staging tests: a real repo whose committed
/// 20-line file has been edited at line 2 and line 18, so the working
/// tree carries two well-separated hunks, opened as an SCM diff.
fn scm_two_hunk_app() -> (tempfile::TempDir, App) {
    use crate::git::{ChangeEntry, ChangeKind};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let git = |args: &[&str]| git_ok(root, args);
    git_init(root);
    git(&["config", "user.email", "t@t"]);
    git(&["config", "user.name", "t"]);
    let original: String = (1..=20).map(|i| format!("line{i}\n")).collect();
    std::fs::write(root.join("f.txt"), original).unwrap();
    git(&["add", "f.txt"]);
    git(&["commit", "-q", "-m", "init"]);
    let mut edited: Vec<String> = (1..=20).map(|i| format!("line{i}")).collect();
    edited[1] = "LINE2".into();
    edited[17] = "LINE18".into();
    std::fs::write(root.join("f.txt"), edited.join("\n") + "\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.source_control.entries = vec![ChangeEntry {
        path: "f.txt".into(),
        kind: ChangeKind::Modified,
        ..Default::default()
    }];
    app.set_sidebar_view(SidebarView::SourceControl);
    app.open_source_control_entry(0);
    assert!(app.editor.diff.is_some(), "the SCM diff must be open");
    (tmp, app)
}

/// #965: in an SCM diff, `s` stages only the first visible hunk (when no caret)
/// or the hunk under the caret, committing from the commit box commits only
/// that staged hunk, and `u` unstages only the hunk under the caret.
#[test]
fn scm_diff_hunk_stage_unstage_and_commit_staged_hunk() {
    // Stage with no caret (first visible hunk) and commit only that staged hunk.
    let (tmp, mut app) = scm_two_hunk_app();
    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    let staged = git_stdout_untrimmed(tmp.path(), &["diff", "--cached"]);
    assert!(
        staged.contains("+LINE2") && !staged.contains("LINE18"),
        "{staged}"
    );
    app.source_control.message = String::from("Ship line 2");
    app.source_control.message_cursor = 11;
    app.commit_source_control();
    wait_for_git_net(&mut app);
    let committed = git_stdout_untrimmed(tmp.path(), &["show", "HEAD:f.txt"]);
    assert!(
        committed.contains("LINE2") && !committed.contains("LINE18"),
        "only the staged hunk is committed: {committed}"
    );
    let unstaged = git_stdout_untrimmed(tmp.path(), &["diff"]);
    assert!(unstaged.contains("+LINE18"), "{unstaged}");

    // Stage hunk under caret, then stage all and unstage only hunk under caret.
    let (tmp, mut app) = scm_two_hunk_app();
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Right, 1, 0);
    press(&mut app, KeyCode::Char('s'), KeyModifiers::ALT);
    let staged = git_stdout_untrimmed(tmp.path(), &["diff", "--cached"]);
    assert!(
        staged.contains("+LINE2") && !staged.contains("LINE18"),
        "{staged}"
    );
    let unstaged = git_stdout_untrimmed(tmp.path(), &["diff"]);
    assert!(unstaged.contains("+LINE18"), "{unstaged}");

    assert!(git_succeeds(tmp.path(), &["add", "f.txt"]));
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Right, 1, 0);
    press(&mut app, KeyCode::Char('u'), KeyModifiers::ALT);
    let staged = git_stdout_untrimmed(tmp.path(), &["diff", "--cached"]);
    assert!(
        !staged.contains("LINE2") && staged.contains("+LINE18"),
        "{staged}"
    );
}

/// In an SCM diff, `r` reverts only the hunk under the selection immediately,
/// with no confirmation popup.
#[test]
fn scm_diff_hunk_revert_applies_immediately() {
    let (tmp, mut app) = scm_two_hunk_app();
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Right, 1, 0);
    press(&mut app, KeyCode::Char('r'), KeyModifiers::ALT);
    assert!(
        app.status.contains("Reverted hunk"),
        "r must revert without a confirm: {}",
        app.status
    );
    let after = std::fs::read_to_string(tmp.path().join("f.txt")).unwrap();
    assert!(after.contains("line2") && !after.contains("LINE2"));
    assert!(after.contains("LINE18"), "hunk 2 must survive the revert");
}

/// A `GitStatus` on `main` in a repository, clean or dirty.
fn branch_status(dirty: bool) -> crate::git::GitStatus {
    crate::git::GitStatus {
        in_repo: true,
        branch: Some("main".into()),
        dirty,
        ..Default::default()
    }
}

/// #2660: `git_status_spans` is empty outside a repo, renders clean/dirty
/// branch styles and amber dot, honours light theme text colour, and shows
/// detached hashes and ahead/behind counts.
#[test]
fn git_status_spans_cover_repo_states_and_themes() {
    let theme = crate::theme::Theme::default();
    let tones = StatusTones::new(theme, status_bar_bg(theme));

    assert!(git_status_spans(&crate::git::GitStatus::default(), theme).is_empty());

    // Clean branch: no dirty dot, bar text tone, accent branch glyph.
    let clean_st = branch_status(false);
    let clean = git_status_spans(&clean_st, theme);
    let joined: String = clean.iter().map(|s| s.content.as_ref()).collect();
    assert!(!joined.contains(GIT_DIRTY_DOT), "{joined}");
    let clean_branch = clean
        .iter()
        .find(|s| s.content.contains("main"))
        .expect("branch span");
    assert_eq!(clean_branch.style.fg, Some(tones.text));
    let glyph = clean
        .iter()
        .find(|s| s.content.contains('\u{ea68}'))
        .expect("branch glyph");
    assert_eq!(glyph.style.fg, Some(theme.accent()));

    // Dirty branch: adds amber dot while keeping the branch's style.
    let dirty_st = branch_status(true);
    let dirty = git_status_spans(&dirty_st, theme);
    let dirty_branch = dirty
        .iter()
        .find(|s| s.content.contains("main"))
        .expect("branch span");
    assert_eq!(dirty_branch.style, clean_branch.style);
    let dot = dirty
        .iter()
        .find(|s| s.content.contains(GIT_DIRTY_DOT))
        .expect("dirty dot");
    assert_eq!(dot.style.fg, Some(theme.ui(GIT_DIRTY_COLOR)));

    // Light non-HC theme uses syntax().fg for the branch name.
    let light = crate::theme::Theme::all()
        .iter()
        .find(|t| t.is_light() && !t.high_contrast())
        .copied()
        .expect("a bundled light theme");
    let (r, g, b) = light.syntax().fg;
    let light_spans = git_status_spans(&clean_st, light);
    let light_branch = light_spans
        .iter()
        .find(|s| s.content.contains("main"))
        .expect("branch span");
    assert_eq!(light_branch.style.fg, Some(Color::Rgb(r, g, b)));

    // Detached HEAD renders short hash when branch is None.
    let detached = crate::git::GitStatus {
        in_repo: true,
        detached_hash: Some("abc1234".into()),
        ..Default::default()
    };
    let joined: String = git_status_spans(&detached, theme)
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(joined.contains("abc1234"));

    // Ahead/behind counts render arrows and numbers.
    let ahead_behind = crate::git::GitStatus {
        in_repo: true,
        branch: Some("main".into()),
        ahead: 2,
        behind: 1,
        ..Default::default()
    };
    let joined: String = git_status_spans(&ahead_behind, theme)
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(joined.contains("↑2") && joined.contains("↓1"));
}

/// Pressing Enter on a removed line in a single-file SCM diff or on a file
/// line in a multi-file `git diff --staged` opens the real working file at
/// the corresponding line.
#[test]
fn enter_in_single_and_multifile_git_diffs_opens_working_file() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let foo = tmp.path().join("foo.txt");
    std::fs::write(&foo, "alpha\ncharlie\n").unwrap();
    let label = std::path::PathBuf::from("foo.txt (HEAD)");
    app.editor
        .open_head_diff_with_text(label, "alpha\nbravo\ncharlie\n", &foo, true)
        .unwrap();
    app.focus = Pane::Editor;
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Left, 1, 0);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.editor.diff.is_none(), "status was {:?}", app.status);
    assert_eq!(app.editor.path.as_deref(), Some(foo.as_path()));

    let src_dir = tmp.path().join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    let foo_rs = src_dir.join("foo.rs");
    std::fs::write(&foo_rs, "keep1\nold\nkeep2\n").unwrap();
    let raw = concat!(
        "diff --git a/src/foo.rs b/src/foo.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/src/foo.rs\n",
        "+++ b/src/foo.rs\n",
        "@@ -1,3 +1,4 @@\n",
        " keep1\n",
        "-old\n",
        "+new1\n",
        "+new2\n",
        " keep2\n",
    );
    let label = std::path::PathBuf::from("git diff --staged");
    app.editor.open_git_diff_side_by_side(&label, raw).unwrap();
    app.focus = Pane::Editor;
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Right, 3, 0);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.editor.path.as_deref(), Some(foo_rs.as_path()));
    assert_eq!(app.editor.cursor_row, 1, "+new1 is new-file line 2");
}

#[test]
fn ctrl_d_with_no_anchor_stashes_selected_file() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("a.txt");
    std::fs::write(&f, "v1").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let idx = app
        .tree
        .nodes
        .iter()
        .position(|n| n.path == f)
        .expect("file must appear in tree");
    app.tree.selected = idx;
    app.handle_key(key(KeyCode::Char('d'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(app.compare_anchor.as_deref(), Some(f.as_path()));
}

/// COMMITS graph answers mouse wheel scrolling and scrollbar thumb drag, and
/// a stale `commit_graph.last_scrollbar` rect under Explorer does not deaden
/// the sidebar splitter while a live Source Control scrollbar keeps priority.
#[test]
fn commits_graph_mouse_wheel_scrollbar_drag_and_splitter_hit_test() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.sidebar_view = SidebarView::SourceControl;
    app.show_tree = true;
    app.source_control.status.in_repo = true;
    let commits: Vec<crate::git::GraphCommit> = (0..100)
        .map(|i| crate::git::GraphCommit {
            hash: format!("{i:040x}"),
            short_hash: format!("{i:07x}"),
            parents: vec![format!("{:040x}", i + 1)],
            refs: Vec::new(),
            summary: format!("commit {i}"),
            author: String::from("t"),
            timestamp: crate::git::current_unix_seconds(),
            age_secs: 0,
        })
        .collect();
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    draw(&mut app, 100, 40);

    // Wheel down scrolls the commit graph, wheel up returns to top.
    let area = app.commit_graph.last_area;
    assert!(area.height > 3, "the COMMITS section must render");
    let row = (area.y..area.bottom())
        .find(|&y| app.commit_graph.commit_at(y).is_some())
        .expect("a commit row is drawn");
    let (col, row) = (area.x + 2, row);
    assert!(!rect_contains(app.source_control.last_area, col, row));
    let before = app
        .commit_graph
        .commit_at(row)
        .expect("probe row lands on a commit")
        .hash
        .clone();
    app.handle_mouse(mouse(MouseEventKind::ScrollDown, col, row));
    let after = app
        .commit_graph
        .commit_at(row)
        .expect("scrolled probe row still lands on a commit")
        .hash
        .clone();
    assert_ne!(before, after);
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, col, row));
    assert_eq!(
        app.commit_graph.commit_at(row).map(|c| c.hash.as_str()),
        Some(before.as_str())
    );

    // Dragging the scrollbar thumb to the bottom scrolls the graph.
    let bar = app.commit_graph.last_scrollbar;
    assert!(bar.width > 0 && bar.height > 2);
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), bar.x, bar.y));
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        bar.x,
        bar.y + bar.height - 1,
    ));
    assert_ne!(
        app.commit_graph.commit_at(row).map(|c| c.hash.as_str()),
        Some(before.as_str())
    );
    app.handle_mouse(mouse(MouseEventKind::Up(MouseButton::Left), bar.x, bar.y));

    // Stale commit_graph.last_scrollbar outside Source Control never blocks splitter.
    app.sidebar_splitter_x = Some(36);
    app.last_content_width = 60;
    app.last_content_height = 20;
    app.sidebar_width = 32;
    app.commit_graph.last_scrollbar = Rect {
        x: 35,
        y: 4,
        width: 1,
        height: 10,
    };
    app.sidebar_view = SidebarView::Explorer;
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 35, 5));
    assert_eq!(app.gesture, Some(Gesture::Splitter(SplitterDrag::Sidebar)));
    app.handle_mouse(mouse(MouseEventKind::Up(MouseButton::Left), 35, 5));
    app.sidebar_view = SidebarView::SourceControl;
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 35, 5));
    assert!(!matches!(app.gesture, Some(Gesture::Splitter(_))));
}

#[test]
fn a_graph_refresh_swallowed_by_an_inflight_fetch_refires_when_the_reply_drains() {
    // Make Root during an in-flight COMMITS fetch: set_root clears the
    // panel and triggers a refresh, but the inflight latch swallows it,
    // and the old root's reply is then dropped by the drain's root tag.
    // Without a queued re-fire nothing refetches until HEAD next moves,
    // so the panel sits on "Loading" indefinitely.
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    // Settle any startup fetch so the latch state is ours alone.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while app.graph_fetch.is_some() {
        app.sync_explorer_panels();
        assert!(
            std::time::Instant::now() < deadline,
            "startup graph fetch must settle"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // A fetch is mid-flight for the old root when the trigger arrives; the
    // root change has cleared the panel back to "Loading". Its stale reply
    // lands next and is dropped by the root tag.
    app.commit_graph.clear();
    app.graph_fetch = Some(crate::jobs::Job::finished((
        std::path::PathBuf::from("/since-left/root"),
        None,
        Vec::new(),
        Vec::new(),
    )));
    app.refresh_commit_graph();
    // The re-fire is the contract, but the inflight latch is transient: the
    // drain that re-fires can also drain the re-fired worker's reply in the
    // SAME call (an empty root answers in microseconds), legitimately
    // clearing the latch again. Poll the resolved outcome instead: the
    // cleared panel must leave "Loading" with rows for the CURRENT root.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !app.commit_graph.is_loaded() {
        app.sync_explorer_panels();
        assert!(
            std::time::Instant::now() < deadline,
            "the trigger swallowed during flight must re-fire once the stale reply drains"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// #2564: a fetch whose thread crashed is no longer in flight. The crash
/// notice tells the user; the next refresh then fetches again, instead of
/// only queueing behind it until a restart.
#[test]
fn a_commit_graph_fetch_whose_thread_crashed_lets_the_next_one_run() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while app.graph_fetch.is_some() {
        app.sync_explorer_panels();
        assert!(
            std::time::Instant::now() < deadline,
            "startup graph fetch must settle"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.graph_fetch = Some(
        crate::jobs::Job::spawn(
            "commit-graph",
            crate::jobs::Start::Now,
            || -> (
                std::path::PathBuf,
                Option<String>,
                Vec<crate::git::GraphRow>,
                Vec<crate::git::GraphBranch>,
            ) { panic!("the fetch crashed (on purpose, in a test)") },
        )
        .unwrap(),
    );
    crate::test_budget::await_spawned(
        std::time::Duration::from_secs(1),
        "the crashed fetch to settle",
        || {
            app.sync_explorer_panels();
            app.graph_fetch.is_none()
        },
    );
    app.refresh_commit_graph();
    assert!(
        app.graph_fetch.is_some(),
        "the next refresh started a fetch"
    );
    assert!(!app.graph_refetch_queued, "rather than only queueing one");
}

#[test]
fn clicking_source_control_does_not_block_on_git_and_posts_a_changes_request() {
    // Regression for the user-reported "Source Control click feels
    // sluggish vs the other sidebar icons" bug. The cause was a
    // synchronous `git status --porcelain` shell-out from
    // `refresh_source_control` running on the UI thread, costing
    // 15-50 ms per click on a small repo and 100-300 ms on a large
    // one. The fix routes every git status query through a
    // background worker; the click path now does a single
    // non-blocking `mpsc::Sender::send` and returns within the
    // microsecond range.
    let tmp = tempfile::tempdir().unwrap();
    git_init_with_identity(tmp.path());
    std::fs::write(tmp.path().join("dirty.txt"), "x").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    // Pretend the worker is idle by draining its initial Status
    // response (App::new posts one to seed the badge). This isn't
    // strictly required for the assertion but keeps the test from
    // racing with that startup reply.
    std::thread::sleep(std::time::Duration::from_millis(150));
    let _ = app.drain_git_responses();
    // The synchronous shell-out used to take 15-50 ms minimum on
    // any real machine; an order of magnitude headroom catches the
    // regression even on a fast CI box. A single wall-clock sample
    // measures the scheduler as much as the code under suite load
    // (#57): one preemption between the clock reads adds milliseconds
    // with no regression present. The MINIMUM of several attempts is
    // immune — a preemption doesn't repeat on every try, while a
    // genuine synchronous shell-out fails all of them.
    let mut fastest = std::time::Duration::MAX;
    for _ in 0..5 {
        let started = std::time::Instant::now();
        app.set_sidebar_view(SidebarView::SourceControl);
        fastest = fastest.min(started.elapsed());
    }
    assert!(
        fastest < std::time::Duration::from_millis(5),
        "Source Control click must not block on git; fastest of 5 took {fastest:?}",
    );
    // The Changes request must have landed on the worker — give it
    // up to 2 s to respond, then drain. The response carries the
    // single untracked file we wrote above.
    let mut got_changes = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while std::time::Instant::now() < deadline {
        if app.drain_git_responses() && !app.source_control.entries.is_empty() {
            got_changes = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        got_changes,
        "the worker must reply with the dirty file's Changes entry; entries = {:?}",
        app.source_control.entries,
    );
}

/// #1513: the git worker's status response populates both explorer git
/// decorations (propagated to parent folders, excluding workspace root) and
/// the ignored-paths set for `.gitignore` rules.
#[test]
fn git_worker_status_response_feeds_explorer_decorations_and_ignored_set() {
    use crate::git::GitDecoration as D;
    let tmp = tempfile::tempdir().unwrap();
    git_init(tmp.path());
    std::fs::create_dir(tmp.path().join("pkg")).unwrap();
    std::fs::write(tmp.path().join("pkg/new.py"), "x = 1\n").unwrap();
    std::fs::write(tmp.path().join(".gitignore"), "build/\n").unwrap();
    std::fs::create_dir(tmp.path().join("build")).unwrap();
    std::fs::write(tmp.path().join("build/out.txt"), "").unwrap();

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while (app.tree.git_decorations.is_empty() || app.tree.ignored.is_empty())
        && std::time::Instant::now() < deadline
    {
        let _ = app.drain_git_responses();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(
        app.tree.git_decoration(&tmp.path().join("pkg/new.py")),
        Some(D::Untracked)
    );
    assert_eq!(
        app.tree.git_decoration(&tmp.path().join("pkg")),
        Some(D::Untracked)
    );
    assert_eq!(app.tree.git_decoration(tmp.path()), None);
    assert!(app.tree.is_ignored(&tmp.path().join("build")));
    assert!(app.tree.is_ignored(&tmp.path().join("build/out.txt")));
    assert!(!app.tree.is_ignored(&tmp.path().join(".gitignore")));
}

#[test]
fn source_control_stages_a_toplevel_entry_from_a_subdir_workspace() {
    // #139: porcelain paths are toplevel-relative, but every Source
    // Control operation ran `git -C <workspace_root>` with them as
    // cwd-relative pathspecs. A workspace rooted in a repo SUBDIR could
    // not stage anything living outside that subdir.
    let outer = tempfile::tempdir().unwrap();
    let repo = outer.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git_init_with_identity(&repo);
    std::fs::write(repo.join("seed.txt"), "one\ntwo\n").unwrap();
    let sub = repo.join("crates").join("foo");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("keep.txt"), "x\n").unwrap();
    for args in [vec!["add", "."], vec!["commit", "-qm", "init"]] {
        git_ok(&repo, &args);
    }
    // A tracked TOPLEVEL file goes dirty while the workspace opens the
    // subdirectory two levels down.
    std::fs::write(repo.join("seed.txt"), "one\ntwo\nthree\n").unwrap();

    let mut app = App::new(sub.clone()).unwrap();
    app.refresh_source_control();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut entry_idx = None;
    while std::time::Instant::now() < deadline {
        let _ = app.drain_git_responses();
        if let Some(i) = app
            .source_control
            .entries
            .iter()
            .position(|e| e.path == "seed.txt")
        {
            entry_idx = Some(i);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let entry_idx = entry_idx
        .expect("the panel lists the toplevel-relative porcelain entry from a subdir workspace");
    assert_eq!(
        app.scm_root().canonicalize().unwrap(),
        repo.canonicalize().unwrap(),
        "the discovered repo root rides the status reply"
    );

    app.stage_source_control_entry(entry_idx);

    let staged = git_ok(&repo, &["diff", "--cached", "--name-only"]);
    assert!(
        staged.contains("seed.txt"),
        "staging from the panel must address the file by its toplevel-relative path; \
         `git -C <subdir> add seed.txt` matches nothing"
    );
}

#[test]
fn change_workspace_root_into_a_git_subdir_flips_source_control_into_repo_state() {
    // Regression for the user's "Make Root into a .git-bearing folder
    // doesn't update Source Control" bug: the git worker thread was
    // spawned ONCE with the initial root captured by value. After
    // change_workspace_root, the worker kept shelling git status
    // against the OLD root, so the Source Control panel stayed in
    // its no-repo empty state even though the new root was a real
    // git tree.
    let outer = tempfile::tempdir().unwrap();
    let repo = outer.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git_init_with_identity(&repo);
    let mut app = App::new(outer.path().to_path_buf()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(150));
    let _ = app.drain_git_responses();
    assert!(
        !app.source_control.status.in_repo,
        "preconditions: outer dir must NOT be a git repo"
    );

    app.change_workspace_root(repo.clone());

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut flipped = false;
    while std::time::Instant::now() < deadline {
        if app.drain_git_responses() && app.source_control.status.in_repo {
            flipped = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        flipped,
        "after Make Root into a real git tree the worker must re-query against the new root and the Source Control panel must report in_repo=true; saw status={:?}",
        app.source_control.status,
    );
    assert_eq!(app.source_control.status.branch.as_deref(), Some("main"));
}

/// #2901: a push landing in the workspace it started in reports under the
/// commit box, switching workspaces clears previous feedback, and an in-flight
/// push from the left-behind workspace reports only in the status bar.
#[test]
fn workspace_switch_clears_commit_feedback_and_ignores_stale_push() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let mut app = App::new(a.clone()).unwrap();

    // Push landing in the same workspace reports under the commit box.
    app.spawn_git_net("push", || {
        Box::new(|app: &mut App| app.finish_push(Ok(String::new())))
    });
    wait_for_git_net(&mut app);
    assert_eq!(app.status, "Pushed");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("pushed")
    );

    // Switching workspace clears existing error feedback under the commit box.
    app.finish_push(Err(String::from("rejected")));
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("push failed: rejected")
    );
    assert!(app.source_control.commit_feedback_is_error);
    app.change_workspace_root(b);
    assert_eq!(app.source_control.commit_feedback, None);
    assert!(!app.source_control.commit_feedback_is_error);

    // An in-flight push from the old workspace updates status bar only.
    let (go, wait) = std::sync::mpsc::channel::<()>();
    app.spawn_git_net("push", move || {
        let _ = wait.recv();
        Box::new(|app: &mut App| app.finish_push(Ok(String::new())))
    });
    assert!(app.git_net_job.is_some(), "the push is in flight");
    app.change_workspace_root(a);
    go.send(()).unwrap();
    wait_for_git_net(&mut app);
    assert_eq!(app.status, "Pushed");
    assert_eq!(app.source_control.commit_feedback, None);
    assert!(!app.source_control.commit_feedback_is_error);
}

/// #2901 review: pinning Source Control to another folder's repository clears
/// the commit box feedback and keeps an in-flight push started on the first
/// repository from writing under the second repository's commit box.
#[test]
fn repo_switch_clears_commit_feedback_and_ignores_stale_push() {
    let (_tmp, mut app, a, b) = scm_with_two_repositories();
    app.finish_push(Err(String::from("rejected")));
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("push failed: rejected")
    );
    app.pin_scm_repository(b);
    assert_eq!(app.source_control.commit_feedback, None);
    assert!(!app.source_control.commit_feedback_is_error);

    let (go, wait) = std::sync::mpsc::channel::<()>();
    app.spawn_git_net("push", move || {
        let _ = wait.recv();
        Box::new(|app: &mut App| app.finish_push(Ok(String::new())))
    });
    app.pin_scm_repository(a);
    go.send(()).unwrap();
    wait_for_git_net(&mut app);
    assert_eq!(app.status, "Pushed");
    assert_eq!(app.source_control.commit_feedback, None);
    assert!(!app.source_control.commit_feedback_is_error);
}

/// 多仓库下切换活动仓库（REPOSITORIES 行 pin，走 `seed_active_scm`）退出旧仓库
/// 历史详情，并使仍在进行的旧详情加载过期，不把旧仓库内容留在新仓库面板。
#[test]
fn repo_switch_clears_commit_detail_and_drops_pending_detail_load() {
    let (_tmp, mut app, a, b) = scm_with_two_repositories();
    for repo in [&a, &b] {
        git_ok(repo, &["add", "."]);
        git_ok(
            repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-qm",
                "repo commit",
            ],
        );
    }
    let commit = crate::git::commit_graph(&a, 10)
        .into_iter()
        .next()
        .expect("第一仓库有提交");
    assert!(app.git_view_job.is_none());

    // 第一仓库进入历史详情。
    app.open_commit_detail(&commit.hash, &commit.short_hash);
    finish_git_view(&mut app, "the first repository commit detail");
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("第一仓库进入详情");
    assert_eq!(detail.mode.short_label(), commit.short_hash);
    assert_eq!(
        detail.root.canonicalize().unwrap(),
        a,
        "详情数据属于第一仓库"
    );
    assert!(
        detail.entries.iter().any(|e| e.path == "f.txt"),
        "{:?}",
        detail.entries
    );

    // 点击 REPOSITORIES 的第二个仓库（pin_scm_repository）：退出第一仓库详情。
    app.pin_scm_repository(b.clone());
    assert_eq!(app.active_scm_root, b);
    assert!(
        app.source_control.detail.is_none(),
        "切换仓库清掉旧仓库详情"
    );
    assert_eq!(
        app.status, "Showing working changes",
        "切换仓库恢复工作区状态"
    );
    assert!(app.editor.path.is_none(), "切换仓库不打开旧详情文件");

    // 切回第一仓库发起详情加载，加载中再切到第二仓库：旧请求过期不弹回。
    app.pin_scm_repository(a.clone());
    assert_eq!(app.active_scm_root, a);
    app.open_commit_detail(&commit.hash, &commit.short_hash);
    assert!(app.git_view_job.is_some(), "旧仓库详情正在加载");
    app.pin_scm_repository(b.clone());
    assert_eq!(app.active_scm_root, b);
    assert!(app.source_control.detail.is_none());
    assert_eq!(
        app.status, "Showing working changes",
        "加载中切仓库也恢复工作区状态"
    );
    finish_git_view(&mut app, "the superseded first-repository detail");
    assert!(
        app.source_control.detail.is_none(),
        "切换仓库后旧仓库详情加载结果被丢弃"
    );
    assert!(
        !app.status.starts_with("Showing commit"),
        "状态栏不显示过期详情：{}",
        app.status
    );
}

/// #1350: Undo Last Commit (from menu and command palette) restores the
/// commit's changes staged and refills an empty box, preserves an existing
/// user draft, and warns before undoing a commit already pushed to upstream.
#[test]
fn undo_last_commit_menu_palette_draft_preservation_and_pushed_warning() {
    use crate::widgets::command_palette::Command;
    use crate::widgets::scm_menu::ScmAction;
    let (tmp, _bare) = repo_with_bare_origin();
    let init = git_ok(tmp.path(), &["rev-parse", "HEAD"]);
    std::fs::write(tmp.path().join("b.txt"), "b\n").unwrap();
    git_ok(tmp.path(), &["add", "b.txt"]);
    git_ok(tmp.path(), &["commit", "-q", "-m", "Add b too early"]);

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.dispatch_scm_action(ScmAction::UndoLastCommit);
    assert_eq!(git_ok(tmp.path(), &["rev-parse", "HEAD"]), init);
    assert_eq!(app.source_control.message, "Add b too early");
    assert_eq!(
        git_ok(tmp.path(), &["diff", "--cached", "--name-only"]),
        "b.txt"
    );
    assert!(
        !app.source_control.commit_feedback_is_error,
        "{:?}",
        app.source_control.commit_feedback
    );

    // Existing typed draft is preserved instead of overwritten.
    git_ok(tmp.path(), &["commit", "-q", "-m", "second"]);
    app.source_control.message.clear();
    app.source_control.message_cursor = 0;
    app.source_control.insert_str("my draft");
    app.dispatch_scm_action(ScmAction::UndoLastCommit);
    assert_eq!(app.source_control.message, "my draft");
    assert_eq!(git_ok(tmp.path(), &["log", "-1", "--format=%s"]), "init");

    // Palette command runs Undo Last Commit too.
    git_ok(tmp.path(), &["commit", "-q", "-m", "third"]);
    app.source_control.message.clear();
    app.source_control.message_cursor = 0;
    let cmd = Command::from_id("git_undo_last_commit").expect("Undo Last Commit command");
    assert_eq!(cmd.title(), "Git: Undo Last Commit");
    app.run_command(cmd);
    assert_eq!(app.source_control.message, "third");

    // A pushed commit warns once about force push and undoes on the second ask.
    app.source_control.message.clear();
    app.source_control.message_cursor = 0;
    app.dispatch_scm_action(ScmAction::UndoLastCommit);
    assert_eq!(git_ok(tmp.path(), &["rev-parse", "HEAD"]), init, "not yet");
    let warning = app
        .source_control
        .commit_feedback
        .clone()
        .unwrap_or_default();
    assert!(warning.contains("force push"), "{warning}");
    app.dispatch_scm_action(ScmAction::UndoLastCommit);
    assert_eq!(app.source_control.message, "init", "second ask undoes it");
}

/// #1352: editor hunk commands stage or revert only the caret's hunk, refuse
/// dirty buffers, unchanged lines, and local-history snapshot diffs, and F7
/// on a clean file leaves the caret put.
#[test]
fn editor_hunk_actions_stage_revert_and_refuse_invalid_targets() {
    use crate::widgets::command_palette::Command;
    let (mut app, t) = app_with_change_bars();

    // Unchanged line has no hunk; clean file has no next change on F7.
    app.editor.cursor_row = 0;
    app.run_command(Command::StageHunk);
    assert!(app.status.contains("No change"), "{}", app.status);
    assert_eq!(git_stdout(t.path(), &["diff", "--cached"]), "");
    app.editor.open_pinned(&t.path().join("seed.txt")).unwrap();
    app.sync_git_gutters();
    app.editor.cursor_row = 0;
    press(&mut app, KeyCode::F(7), KeyModifiers::NONE);
    assert_eq!(app.editor.cursor_row, 0);

    // Stage Hunk stages only line 5's hunk and leaves line 9's deletion unstaged.
    app.editor.open_pinned(&t.path().join("v.txt")).unwrap();
    app.sync_git_gutters();
    app.editor.cursor_row = 4;
    app.run_command(Command::StageHunk);
    let staged = git_stdout(t.path(), &["diff", "--cached"]);
    assert!(staged.contains("+value_FIVE"), "{staged}\n{}", app.status);
    assert!(!staged.contains("-value_9"), "{staged}");
    let unstaged = git_stdout(t.path(), &["diff"]);
    assert!(unstaged.contains("-value_9"), "{unstaged}");
    git_ok(t.path(), &["reset", "-q"]);

    // Dirty buffer refuses hunk actions and asks to save first.
    app.editor.insert_str("x");
    app.run_command(Command::RevertHunk);
    assert!(app.status.contains("Save"), "{}", app.status);
    assert!(
        std::fs::read_to_string(t.path().join("v.txt"))
            .unwrap()
            .contains("value_FIVE")
    );

    // Clean buffer reverts only line 5's hunk in both disk and tab, with no
    // confirm dialog in between.
    revert_file(&mut app);
    app.editor.cursor_row = 4;
    app.run_command(Command::RevertHunk);
    assert!(
        app.status.contains("Reverted hunk"),
        "RevertHunk must apply immediately: {}",
        app.status
    );
    let disk = std::fs::read_to_string(t.path().join("v.txt")).unwrap();
    assert!(
        disk.contains("value_5\n") && !disk.contains("value_FIVE"),
        "{disk}"
    );
    assert!(!disk.contains("value_9\n"), "the other hunk stays");
    assert_eq!(app.editor.lines[4], "value_5");

    // Local-history snapshot diffs refuse hunk actions.
    app.editor
        .open_head_diff_with_text(
            PathBuf::from("v.txt (local snapshot)"),
            "old\n",
            &t.path().join("v.txt"),
            false,
        )
        .unwrap();
    app.stage_hunk_at_caret();
    assert_eq!(
        app.status,
        "Hunk actions need a working-tree diff from Source Control"
    );
}

/// #3125 review: a staged insertion of Z, then Z taken back off the disk
/// and F added at the end unstaged. The bar at B marks the unstaged
/// deletion of Z, but HEAD and the disk agree on B — a HEAD-vs-disk patch
/// cannot express it, and the old code picked the NEXT change (F) and
/// reverted that instead. Refuse, and leave F and the index alone.
#[test]
fn hunk_actions_in_the_editor_refuse_a_bar_that_head_and_disk_agree_on() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("letters.txt");
    std::fs::write(&f, "A\nB\nC\nD\nE\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    // Stage an insertion of Z after A...
    std::fs::write(&f, "A\nZ\nB\nC\nD\nE\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    // ...then take Z back off the disk and add F at the end, unstaged.
    std::fs::write(&f, "A\nB\nC\nD\nE\nF\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    // The bar at B (row 1) marks the unstaged deletion of Z.
    assert!(
        matches!(
            app.editor.current_git_mark_at(1),
            Some(crate::widgets::editor::GitMark::Deleted { staged: false })
        ),
        "the fixture must put an unstaged deletion bar on B"
    );
    app.editor.cursor_row = 1;
    app.run_command(crate::widgets::command_palette::Command::RevertHunk);
    assert!(app.status.contains("against HEAD"), "{}", app.status);
    let disk = std::fs::read_to_string(&f).unwrap();
    assert!(disk.contains("F\n"), "F must survive: {disk}");
    let staged = git_stdout(root, &["diff", "--cached"]);
    assert!(staged.contains("+Z"), "Z must stay staged: {staged}");
}

/// #3125 review round 2: a deletion at end of file has no line after the
/// run, so its bar (and the caret) sits on the file's last line with the
/// Removed row just BELOW — the action must still reach it, not refuse.
#[test]
fn stage_hunk_in_the_editor_reaches_a_deletion_at_end_of_file() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("letters.txt");
    std::fs::write(&f, "A\nB\nC\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    // Delete the last line, unstaged; its bar sits on B (row 1).
    std::fs::write(&f, "A\nB\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    assert!(
        matches!(
            app.editor.current_git_mark_at(1),
            Some(crate::widgets::editor::GitMark::Deleted { staged: false })
        ),
        "the fixture must put the deletion bar on the last line"
    );
    app.editor.cursor_row = 1;
    app.run_command(crate::widgets::command_palette::Command::StageHunk);
    let staged = git_stdout(root, &["diff", "--cached"]);
    assert!(staged.contains("-C"), "{staged}\n{}", app.status);
}

/// The staged form likewise: unstage reaches a staged deletion at end of
/// file through the editor tab's bar.
#[test]
fn unstage_hunk_in_the_editor_reaches_a_staged_deletion_at_end_of_file() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("letters.txt");
    std::fs::write(&f, "A\nB\nC\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    // Delete the last line and stage it; the dim bar sits on B (row 1).
    std::fs::write(&f, "A\nB\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    assert!(
        matches!(
            app.editor.current_git_mark_at(1),
            Some(crate::widgets::editor::GitMark::Deleted { staged: true })
        ),
        "the fixture must put a staged deletion bar on the last line"
    );
    app.editor.cursor_row = 1;
    app.run_command(crate::widgets::command_palette::Command::UnstageHunk);
    let staged = git_stdout(root, &["diff", "--cached"]);
    assert!(
        staged.is_empty(),
        "the staged deletion must unstage: [{staged}]\n{}",
        app.status
    );
    let unstaged = git_stdout(root, &["diff", "--name-only"]);
    assert!(
        unstaged.contains("letters.txt"),
        "and reappear as unstaged: {unstaged}"
    );
}

/// Round 3: the trailing run may be several lines long — HEAD A B C D,
/// disk A B, the bar on B must still stage both C and D.
#[test]
fn stage_hunk_in_the_editor_reaches_a_multi_line_trailing_deletion() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("letters.txt");
    std::fs::write(&f, "A\nB\nC\nD\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    std::fs::write(&f, "A\nB\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    assert!(
        matches!(
            app.editor.current_git_mark_at(1),
            Some(crate::widgets::editor::GitMark::Deleted { staged: false })
        ),
        "the fixture must put the deletion bar on the last line"
    );
    app.editor.cursor_row = 1;
    app.run_command(crate::widgets::command_palette::Command::StageHunk);
    let staged = git_stdout(root, &["diff", "--cached"]);
    assert!(
        staged.contains("-C") && staged.contains("-D"),
        "{staged}\n{}",
        app.status
    );
}

/// Round 5: an edit above a trailing deletion (HEAD A B C D, disk X B).
/// The bar on B must anchor the hunk on the trailing run — Revert Hunk
/// restores C and D and leaves the X edit alone, not the reverse.
#[test]
fn revert_hunk_anchors_on_a_trailing_deletion_not_the_edit_above_it() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("letters.txt");
    std::fs::write(&f, "A\nB\nC\nD\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    // Edit line 1 and delete the tail, all unstaged; the deletion bar sits on B.
    std::fs::write(&f, "X\nB\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    assert!(
        matches!(
            app.editor.current_git_mark_at(1),
            Some(crate::widgets::editor::GitMark::Deleted { staged: false })
        ),
        "the fixture must put the deletion bar on B"
    );
    app.editor.cursor_row = 1;
    app.run_command(crate::widgets::command_palette::Command::RevertHunk);
    assert!(
        app.status.contains("Reverted hunk"),
        "RevertHunk must apply immediately: {}",
        app.status
    );
    let disk = std::fs::read_to_string(&f).unwrap();
    assert!(
        disk.starts_with("X\n"),
        "the edit above the run must survive: {disk}"
    );
    assert!(
        disk.contains("C\n") && disk.contains("D\n"),
        "the deleted tail must come back: {disk}"
    );
}

#[test]
fn a_new_staged_file_has_addition_bars_before_the_first_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_ok(root, &["init", "-q"]);
    let f = root.join("letters.txt");
    std::fs::write(&f, "A\nB\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    for row in 0..2 {
        assert!(matches!(
            app.editor.current_git_mark_at(row),
            Some(crate::widgets::editor::GitMark::Added { staged: true })
        ));
    }
}

#[test]
fn stage_hunk_follows_the_index_after_an_earlier_staged_deletion() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("letters.txt");
    let original: String = (0..24).map(|i| format!("line {i}\n")).collect();
    std::fs::write(&f, &original).unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    let index = original.replace("line 2\n", "");
    std::fs::write(&f, &index).unwrap();
    git_ok(root, &["add", "letters.txt"]);
    let wanted = index.replace("line 12\n", "");
    let disk = wanted.replace("line 22\n", "");
    std::fs::write(&f, &disk).unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    app.editor.cursor_row = 11;
    assert!(matches!(
        app.editor.current_git_mark_at(11),
        Some(crate::widgets::editor::GitMark::Deleted { staged: false })
    ));
    app.stage_hunk_at_caret();
    assert_eq!(
        crate::git::read_bytes_at_index(root, "letters.txt")
            .unwrap()
            .unwrap(),
        wanted.as_bytes(),
        "{}",
        app.status
    );
    assert_eq!(std::fs::read_to_string(&f).unwrap(), disk);
}

#[test]
fn stage_hunk_refuses_a_new_index_deletion_at_the_same_gutter_row() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let file = root.join("letters.txt");
    std::fs::write(&file, "A\nB\nC\nD\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    let disk = "A\nC\nD\n";
    std::fs::write(&file, disk).unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&file).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    app.editor.cursor_row = 1;
    assert!(matches!(
        app.editor.current_git_mark_at(1),
        Some(crate::widgets::editor::GitMark::Deleted { staged: false })
    ));
    let staged = "A\nreplacement\nC\nD\n";
    std::fs::write(&file, staged).unwrap();
    git_ok(root, &["add", "letters.txt"]);
    std::fs::write(&file, disk).unwrap();
    app.stage_hunk_at_caret();
    assert_eq!(app.status, crate::git::REFUSE_INDEX);
    assert_eq!(
        crate::git::read_bytes_at_index(root, "letters.txt")
            .unwrap()
            .unwrap(),
        staged.as_bytes()
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), disk);
    assert!(app.editor.git_index_for.is_none());
}

#[test]
fn unstaged_deletion_refuses_a_different_head_line_at_the_same_bar() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("letters.txt");
    std::fs::write(&f, "A\nB\nC\nD\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    std::fs::write(&f, "A\nZ\nC\nD\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    std::fs::write(&f, "A\nC\nD\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    app.editor.cursor_row = 1;
    assert!(matches!(
        app.editor.current_git_mark_at(1),
        Some(crate::widgets::editor::GitMark::Deleted { staged: false })
    ));
    assert!(app.editor_hunk_patch_at_caret().is_err());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "A\nC\nD\n");
}

#[test]
fn unstaged_deletion_above_the_caret_does_not_revert_a_staged_tail() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("letters.txt");
    std::fs::write(&f, "A\nB\nC\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    std::fs::write(&f, "A\nZ\nB\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    std::fs::write(&f, "A\nB\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    app.editor.cursor_row = 1;
    assert!(matches!(
        app.editor.current_git_mark_at(1),
        Some(crate::widgets::editor::GitMark::Deleted { staged: false })
    ));
    assert!(app.editor_hunk_patch_at_caret().is_err());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "A\nB\n");
}

/// Round 6: the trailing run must be a pure deletion — a Replaced row at
/// EOF is not the caret's deletion. HEAD A B C, index A Z B C (Z staged),
/// disk A B X (X replaces C unstaged): the bar on B marks the deletion of
/// Z, but the HEAD-vs-disk tail is a replacement — refuse, X and staged Z
/// both survive.
#[test]
fn hunk_actions_refuse_a_deletion_bar_whose_tail_is_a_replacement() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("letters.txt");
    std::fs::write(&f, "A\nB\nC\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    std::fs::write(&f, "A\nZ\nB\nC\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    std::fs::write(&f, "A\nB\nX\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    assert!(
        matches!(
            app.editor.current_git_mark_at(1),
            Some(crate::widgets::editor::GitMark::Deleted { staged: false })
        ),
        "the fixture must put the deletion bar on B"
    );
    app.editor.cursor_row = 1;
    app.run_command(crate::widgets::command_palette::Command::RevertHunk);
    assert!(app.status.contains("against HEAD"), "{}", app.status);
    let disk = std::fs::read_to_string(&f).unwrap();
    assert!(
        disk.contains("X\n"),
        "the unstaged replacement must survive: {disk}"
    );
    let staged = git_stdout(root, &["diff", "--cached"]);
    assert!(staged.contains("+Z"), "Z must stay staged: {staged}");
}

/// Round 3: a deletion bar whose HEAD-vs-disk neighbour is a Replaced run
/// (a staged edit plus a staged insertion later deleted on disk) must be
/// refused too — the row above the caret is a modification, not the
/// caret's deletion, and acting on it would eat an edit the caret is not
/// on.
#[test]
fn hunk_actions_refuse_a_deletion_bar_beside_a_replaced_run() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("letters.txt");
    std::fs::write(&f, "A\nB\nC\nD\nE\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    git_ok(root, &["commit", "-q", "-m", "letters"]);
    // Stage an edit of B to X and an insertion of Z after it...
    std::fs::write(&f, "A\nX\nZ\nC\nD\nE\n").unwrap();
    git_ok(root, &["add", "letters.txt"]);
    // ...then delete Z from the disk, unstaged.
    std::fs::write(&f, "A\nX\nC\nD\nE\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_git_gutters();
    assert!(
        matches!(
            app.editor.current_git_mark_at(2),
            Some(crate::widgets::editor::GitMark::Deleted { staged: false })
        ),
        "the fixture must put the deletion bar on C"
    );
    app.editor.cursor_row = 2;
    app.run_command(crate::widgets::command_palette::Command::RevertHunk);
    assert!(app.status.contains("against HEAD"), "{}", app.status);
    let disk = std::fs::read_to_string(&f).unwrap();
    assert!(disk.contains("X\n"), "the staged edit must survive: {disk}");
    let staged = git_stdout(root, &["diff", "--cached"]);
    assert!(staged.contains("+Z"), "Z must stay staged: {staged}");
}

/// A committed repo with a bare `origin` it has pushed `main` to (#1582).
fn repo_with_bare_origin() -> (tempfile::TempDir, tempfile::TempDir) {
    let tmp = make_committed_repo();
    let bare = tempfile::tempdir().unwrap();
    git_stdout(bare.path(), &["init", "-q", "--bare", "-b", "main"]);
    git_stdout(
        tmp.path(),
        &["remote", "add", "origin", bare.path().to_str().unwrap()],
    );
    git_stdout(tmp.path(), &["push", "-q", "-u", "origin", "main"]);
    (tmp, bare)
}

/// #1582: the Tags menu creates lightweight (blank message) and annotated tags,
/// pushes tags, handles empty remotes and Esc cancellation on remote deletion,
/// deletes confirmed remote tags while keeping local ones, and refuses remote
/// tag operations when no remote exists.
#[test]
fn tags_menu_creates_lightweight_and_annotated_pushes_and_deletes_remote() {
    use crate::widgets::input_prompt::InputPurpose;
    use crate::widgets::scm_menu::ScmAction;
    let (tmp, bare) = repo_with_bare_origin();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();

    // Empty remote reports no tags.
    app.dispatch_scm_action(ScmAction::DeleteRemoteTag);
    wait_for_git_net(&mut app);
    assert!(app.list_picker.is_none());
    assert_eq!(app.status, "No tags on origin");

    // Lightweight tag with blank message.
    app.dispatch_scm_action(ScmAction::CreateTag);
    assert_eq!(
        app.input_prompt.as_ref().map(|p| p.purpose.clone()),
        Some(InputPurpose::CreateTag)
    );
    append_and_submit_prompt(&mut app, "v9.9.9");
    assert_eq!(
        app.input_prompt.as_ref().map(|p| p.purpose.clone()),
        Some(InputPurpose::CreateTagMessage {
            name: String::from("v9.9.9")
        })
    );
    app.submit_input_prompt();
    wait_for_git_net(&mut app);
    assert!(app.input_prompt.is_none());
    assert!(
        crate::git::list_tags(tmp.path())
            .unwrap()
            .contains(&"v9.9.9".to_string())
    );
    assert_eq!(
        git_stdout(tmp.path(), &["cat-file", "-t", "v9.9.9"]),
        "commit"
    );
    git_ok(tmp.path(), &["tag", "-d", "v9.9.9"]);

    // While another Git job runs the prompt keeps what was typed.
    app.dispatch_scm_action(ScmAction::CreateTag);
    append_and_submit_prompt(&mut app, "v0.1");
    let (_running, rx) = std::sync::mpsc::channel();
    app.git_net_job = Some((String::from("clone"), tmp.path().to_path_buf(), rx));
    append_and_submit_prompt(&mut app, "Drafted");
    assert_eq!(app.status, "Git: clone is still running");
    assert!(app.input_prompt.is_some());
    app.git_net_job = None;
    app.submit_input_prompt();
    wait_for_git_net(&mut app);
    assert_eq!(
        git_stdout(
            tmp.path(),
            &["tag", "-l", "--format=%(contents:subject)", "v0.1"]
        ),
        "Drafted"
    );
    git_ok(tmp.path(), &["tag", "-d", "v0.1"]);

    // Annotated tag, pushed to bare origin.
    app.dispatch_scm_action(ScmAction::CreateTag);
    append_and_submit_prompt(&mut app, "v1.0");
    append_and_submit_prompt(&mut app, "Release 1.0");
    wait_for_git_net(&mut app);
    assert_eq!(git_stdout(tmp.path(), &["cat-file", "-t", "v1.0"]), "tag");
    assert_eq!(
        git_stdout(
            tmp.path(),
            &["tag", "-l", "--format=%(contents:subject)", "v1.0"]
        ),
        "Release 1.0"
    );
    app.run_command(crate::widgets::command_palette::Command::GitPushTags);
    wait_for_git_net(&mut app);
    assert!(app.status.starts_with("Pushed tags"), "{}", app.status);
    assert_eq!(git_stdout(bare.path(), &["tag"]), "v1.0");

    // Esc on confirmation keeps the remote tag; Enter deletes remote and keeps local.
    app.dispatch_scm_action(ScmAction::DeleteRemoteTag);
    wait_for_git_net(&mut app);
    let picker = app.list_picker.as_ref().expect("the remote's tags");
    assert_eq!(picker.title, "Delete Remote Tag from origin");
    app.confirm_list_picker();
    assert_eq!(
        app.input_prompt.as_ref().map(|p| p.purpose.clone()),
        Some(InputPurpose::DeleteRemoteTag {
            root: app.scm_root(),
            remote: String::from("origin"),
            name: String::from("v1.0"),
        })
    );
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.input_prompt.is_none() && app.git_net_job.is_none());
    assert_eq!(git_stdout(bare.path(), &["tag"]), "v1.0", "Esc keeps it");

    app.dispatch_scm_action(ScmAction::DeleteRemoteTag);
    wait_for_git_net(&mut app);
    app.confirm_list_picker();
    assert_eq!(
        git_stdout(bare.path(), &["tag"]),
        "v1.0",
        "not before Enter"
    );
    app.submit_input_prompt();
    wait_for_git_net(&mut app);
    assert_eq!(git_stdout(bare.path(), &["tag"]), "", "gone from remote");
    assert_eq!(git_stdout(tmp.path(), &["tag"]), "v1.0", "kept locally");

    // Repo with no remote refuses PushTags and DeleteRemoteTag synchronously.
    let lone = make_committed_repo();
    let mut app = App::new(lone.path().to_path_buf()).unwrap();
    app.dispatch_scm_action(ScmAction::PushTags);
    assert!(app.git_net_job.is_none());
    assert_eq!(app.status, "Push tags: no remote to push tags to");
    app.dispatch_scm_action(ScmAction::DeleteRemoteTag);
    assert!(app.git_net_job.is_none());
    assert_eq!(app.status, "Delete remote tag: no remote to push tags to");
}

/// #1582: the remote-tag deletion stays bound to the repository whose
/// remote was listed. When Source Control has moved to another root by
/// the time the listing lands, the picker is chosen from, or the
/// confirmation is submitted, nothing is deleted.
#[test]
fn a_remote_tag_is_not_deleted_after_source_control_moved_repos() {
    use crate::widgets::input_prompt::InputPurpose;
    use crate::widgets::scm_menu::ScmAction;
    let (tmp, bare) = repo_with_bare_origin();
    git_stdout(tmp.path(), &["tag", "v3"]);
    git_stdout(tmp.path(), &["push", "-q", "origin", "v3"]);
    let other = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let moved = "Delete remote tag cancelled: Source Control moved to another repository";

    // The listing lands after the move: no picker.
    app.show_remote_tags(other.path(), "origin", Ok(vec![String::from("v3")]));
    assert!(app.list_picker.is_none());
    assert_eq!(app.status, moved);

    // The picker was listed for another root: no confirmation.
    app.dispatch_scm_action(ScmAction::DeleteRemoteTag);
    wait_for_git_net(&mut app);
    assert!(app.list_picker.is_some());
    app.remote_tag_root = Some(other.path().to_path_buf());
    app.confirm_list_picker();
    assert!(app.input_prompt.is_none());
    assert_eq!(app.status, moved);

    // The confirmation was for another root: nothing runs.
    app.dispatch_scm_action(ScmAction::DeleteRemoteTag);
    wait_for_git_net(&mut app);
    app.confirm_list_picker();
    match &mut app.input_prompt.as_mut().expect("the confirmation").purpose {
        InputPurpose::DeleteRemoteTag { root, .. } => *root = other.path().to_path_buf(),
        other => panic!("unexpected prompt {other:?}"),
    }
    app.submit_input_prompt();
    assert!(app.input_prompt.is_none() && app.git_net_job.is_none());
    assert_eq!(app.status, moved);
    assert_eq!(
        git_stdout(bare.path(), &["tag"]),
        "v3",
        "kept on the remote"
    );
}

/// #988: Merge, Rebase, Delete Branch, and Create Branch from tailor the
/// branch picker's title, status hint, branch filter, and Create-row
/// availability; deleting an unmerged branch prompts to force-delete with `-D`.
#[test]
fn branch_picker_adapts_per_purpose_and_confirms_force_delete_of_unmerged_branch() {
    use crate::widgets::input_prompt::InputPurpose;
    use crate::widgets::scm_menu::ScmAction;

    let tmp = make_committed_repo();
    git_ok(tmp.path(), &["switch", "-c", "spike"]);
    std::fs::write(tmp.path().join("spike.txt"), "unmerged work\n").unwrap();
    git_ok(tmp.path(), &["add", "spike.txt"]);
    git_ok(tmp.path(), &["commit", "-m", "unmerged spike commit"]);
    git_ok(tmp.path(), &["switch", "main"]);

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();

    // Merge picker: titled "Merge Branch", hides current branch `main`, hides Create row.
    app.dispatch_scm_action(ScmAction::Merge);
    {
        let p = app.branch_picker.as_ref().expect("Merge opens picker");
        assert_eq!(p.title, "Merge Branch");
        assert!(!p.allow_create);
        assert!(
            p.branches.iter().all(|b| !b.is_current),
            "Merge must omit current branch: {:?}",
            p.branches
        );
        assert!(app.status.starts_with("Merge branch:"), "{}", app.status);
    }
    type_keys(&mut app, "release/2.0");
    assert_eq!(app.branch_picker.as_ref().unwrap().row_count(), 0);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(app.branch_picker.is_none());
    assert_eq!(
        app.branch_purpose,
        crate::app::BranchPurpose::Checkout,
        "closing a non-checkout picker resets branch_purpose to Checkout"
    );

    for (action, title, hide_current) in [
        (ScmAction::Rebase, "Rebase onto Branch", true),
        (ScmAction::CreateBranchFrom, "Create Branch from", false),
    ] {
        app.dispatch_scm_action(action);
        let p = app.branch_picker.as_ref().unwrap();
        assert_eq!(p.title, title);
        assert!(!p.allow_create);
        assert_eq!(p.branches.iter().any(|b| b.is_current), !hide_current);
        app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
    }

    // Delete picker: titled "Delete Branch", omits `main`, offers force-delete on unmerged `spike`.
    app.dispatch_scm_action(ScmAction::DeleteBranch);
    {
        let p = app.branch_picker.as_ref().expect("Delete opens picker");
        assert_eq!(p.title, "Delete Branch");
        assert!(!p.allow_create);
        assert!(p.branches.iter().all(|b| !b.is_current && !b.is_remote));
        assert!(app.status.starts_with("Delete branch:"), "{}", app.status);
    }
    type_keys(&mut app, "spike");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.branch_picker.is_none());
    let prompt = app
        .input_prompt
        .as_ref()
        .expect("unmerged branch delete must open force-delete confirmation");
    assert!(
        matches!(
            &prompt.purpose,
            InputPurpose::ForceDeleteBranch { name, .. } if name == "spike"
        ),
        "unexpected prompt purpose: {:?}",
        prompt.purpose
    );
    assert!(
        prompt.title.contains("not fully merged"),
        "{}",
        prompt.title
    );

    // Cancelling with Esc keeps the branch intact.
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(app.input_prompt.is_none());
    assert!(
        crate::git::list_branches(tmp.path())
            .unwrap()
            .iter()
            .any(|b| b.checkout_name == "spike"),
        "cancelling force-delete must keep the branch"
    );

    // A different commit at the same name was never confirmed.
    pick_branch_858(&mut app, ScmAction::DeleteBranch, "spike");
    git_ok(tmp.path(), &["branch", "-f", "spike", "main"]);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.status.contains("changed while confirming"),
        "{}",
        app.status
    );
    assert!(crate::git::local_branch_tip(tmp.path(), "spike").is_some());
    git_ok(tmp.path(), &["branch", "-f", "spike", "spike@{1}"]);

    // Confirming with Enter runs `git branch -D spike`.
    pick_branch_858(&mut app, ScmAction::DeleteBranch, "spike");
    assert!(app.input_prompt.is_some());
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.input_prompt.is_none());
    assert!(
        app.status.starts_with("Deleted branch spike"),
        "unexpected status after force delete: {}",
        app.status
    );
    assert!(
        !crate::git::list_branches(tmp.path())
            .unwrap()
            .iter()
            .any(|b| b.checkout_name == "spike"),
        "confirmed force-delete must remove the unmerged branch"
    );
}

// ---- A commit's hooks run off the UI thread (#1153) ----

/// A committed repo with `seed.txt` changed and a `pre-commit` hook that
/// runs `body`.
fn repo_with_pre_commit_hook(body: &str) -> tempfile::TempDir {
    let tmp = make_committed_repo();
    let hook = tmp.path().join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, format!("#!/bin/sh\n{body}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::write(tmp.path().join("seed.txt"), b"changed\n").unwrap();
    tmp
}

/// A hook that runs until the test drops a `go` file next to the repo, or
/// for five seconds, whichever comes first: long enough to tell a commit
/// that waited for it from one that did not.
const HOOK_UNTIL_GO: &str =
    "i=0; while [ ! -f go ] && [ $i -lt 100 ]; do sleep 0.05; i=$((i+1)); done";

fn last_commit_subject(root: &Path) -> String {
    git_stdout(root, &["log", "-1", "--format=%s"])
}

fn app_with_commit_message(root: &Path, message: &str) -> App {
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.message = message.to_string();
    app.source_control.message_cursor = message.chars().count();
    app
}

/// #1153: empty messages refuse synchronously, commit hooks run off the UI
/// thread (refusing overlapping commits and preserving drafts typed while in
/// flight), and a rejecting hook keeps the commit message and reports why.
#[test]
fn commit_hooks_run_off_ui_thread_preserve_inflight_draft_and_handle_rejection() {
    let tmp = repo_with_pre_commit_hook(HOOK_UNTIL_GO);
    let mut app = app_with_commit_message(tmp.path(), "   ");
    app.commit_source_control();
    assert!(app.git_net_job.is_none(), "empty message runs nothing");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("Empty commit message")
    );

    // Non-blocking commit while hook waits on `go`, rejecting a second commit.
    app.source_control.message = String::from("fix: hooked");
    app.source_control.message_cursor = 11;
    let started = std::time::Instant::now();
    app.commit_source_control();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "commit blocked for {:?} on the hook",
        started.elapsed()
    );
    assert!(app.git_net_job.is_some());
    assert_eq!(app.status, "Committing\u{2026} (running hooks)");
    assert_eq!(app.source_control.message, "fix: hooked");
    app.commit_source_control();
    assert!(
        app.status.contains("commit is still running"),
        "{}",
        app.status
    );
    std::fs::write(tmp.path().join("go"), b"").unwrap();
    wait_for_git_net(&mut app);
    assert_eq!(last_commit_subject(tmp.path()), "fix: hooked");
    assert!(app.source_control.message.is_empty());
    assert!(app.status.starts_with("Committed: "), "{}", app.status);

    // A message typed while a commit is in flight is preserved when it lands.
    std::fs::remove_file(tmp.path().join("go")).unwrap();
    std::fs::write(tmp.path().join("seed.txt"), b"changed again\n").unwrap();
    app.source_control.message = String::from("fix: first");
    app.source_control.message_cursor = 10;
    app.commit_source_control();
    app.source_control.message = String::from("fix: the next one");
    std::fs::write(tmp.path().join("go"), b"").unwrap();
    wait_for_git_net(&mut app);
    assert_eq!(last_commit_subject(tmp.path()), "fix: first");
    assert_eq!(app.source_control.message, "fix: the next one");

    // A commit rejected by its hook keeps the message and reports stderr.
    let tmp = repo_with_pre_commit_hook("echo 'lint: 3 problems' >&2; exit 1");
    let mut app = app_with_commit_message(tmp.path(), "wip: broken");
    app.commit_source_control();
    wait_for_git_net(&mut app);
    assert_eq!(last_commit_subject(tmp.path()), "init");
    assert_eq!(app.source_control.message, "wip: broken");
    assert!(app.source_control.commit_feedback_is_error);
    assert!(app.status.contains("lint: 3 problems"), "{}", app.status);
}

/// #1153: Commit & Push and Push run off the UI thread, block overlapping
/// network operations while in flight, and report when the worker lands.
#[test]
fn commit_and_push_and_push_run_off_ui_thread() {
    let tmp = repo_with_pre_commit_hook(HOOK_UNTIL_GO);
    let mut app = app_with_commit_message(tmp.path(), "feat: pushed");
    let started = std::time::Instant::now();
    app.commit_and_push_source_control();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "blocked for {:?} on the hook",
        started.elapsed()
    );
    std::fs::write(tmp.path().join("go"), b"").unwrap();
    wait_for_git_net(&mut app);
    assert_eq!(last_commit_subject(tmp.path()), "feat: pushed");
    wait_for_git_net(&mut app);
    assert!(
        app.status.starts_with("Commit ok; push failed"),
        "with no remote the push that follows fails, after the commit: {}",
        app.status
    );

    let (tmp, bare) = repo_with_bare_origin();
    std::fs::write(tmp.path().join("seed.txt"), b"two\n").unwrap();
    git_ok(tmp.path(), &["commit", "-qam", "two"]);
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.push_source_control();
    assert!(app.git_net_job.is_some(), "the push is in flight");
    app.pull_source_control();
    assert!(app.status.contains("still running"), "{}", app.status);
    wait_for_git_net(&mut app);
    assert!(
        !app.source_control.commit_feedback_is_error,
        "{:?}",
        app.source_control.commit_feedback
    );
    assert_eq!(
        git_stdout_untrimmed(bare.path(), &["rev-parse", "main"]),
        git_stdout_untrimmed(tmp.path(), &["rev-parse", "HEAD"])
    );
}

/// #1356: idle repositories refuse Abort/Continue and omit Abort from the
/// menu; conflicted merges refuse Continue and restore pre-merge HEAD on
/// Abort; conflicted cherry-picks expose Continue/Abort and clean up on Abort;
/// and bisects report Bisect and reset on Abort.
#[test]
fn in_progress_merge_cherry_pick_bisect_and_idle_guards() {
    use crate::git::RepoOp;
    use crate::widgets::command_palette::Command;
    use crate::widgets::scm_menu::{Node, ScmAction};
    let tmp = diverged_repo();
    let p = tmp.path();
    let before = git_stdout(p, &["rev-parse", "HEAD"]);
    let mut app = App::new(p.to_path_buf()).unwrap();

    // Idle state refuses Abort and Continue and offers no Abort in menu.
    assert_eq!(crate::git::repo_operation(p), None);
    app.run_command(Command::GitAbortOperation);
    assert!(app.status.contains("No merge"), "{}", app.status);
    app.run_command(Command::GitContinueOperation);
    wait_for_git_net(&mut app);
    assert!(app.status.contains("No "), "{}", app.status);
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), before);
    assert!(
        !crate::widgets::scm_menu::menu_for(None)
            .iter()
            .any(|n| matches!(n, Node::Item(l) if l.action == ScmAction::AbortOperation))
    );

    // Conflicted merge refuses Continue and restores HEAD + clean tree on Abort.
    assert!(!git_succeeds(p, &["merge", "feat"]), "merge must conflict");
    assert_eq!(crate::git::repo_operation(p), Some(RepoOp::Merge));
    app.run_command(Command::GitContinueOperation);
    wait_for_git_net(&mut app);
    assert_eq!(crate::git::repo_operation(p), Some(RepoOp::Merge));
    assert!(app.status.contains("Commit"), "{}", app.status);
    app.dispatch_scm_action(ScmAction::AbortOperation);
    assert_eq!(crate::git::repo_operation(p), None, "{}", app.status);
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), before);
    assert_eq!(git_stdout(p, &["status", "--porcelain"]), "");

    // Conflicted cherry-pick exposes Continue + Abort in menu and cleans up on Abort.
    assert!(!git_succeeds(p, &["cherry-pick", "feat"]));
    assert_eq!(crate::git::repo_operation(p), Some(RepoOp::CherryPick));
    let actions: Vec<ScmAction> = crate::widgets::scm_menu::menu_for(Some(RepoOp::CherryPick))
        .iter()
        .filter_map(|n| match n {
            Node::Item(l) => Some(l.action),
            _ => None,
        })
        .collect();
    assert!(actions.contains(&ScmAction::ContinueOperation));
    assert!(actions.contains(&ScmAction::AbortOperation));
    app.run_command(Command::GitAbortOperation);
    assert_eq!(crate::git::repo_operation(p), None, "{}", app.status);
    assert_eq!(git_stdout(p, &["status", "--porcelain"]), "");

    // Bisect reports Bisect and resets via Abort.
    assert!(git_succeeds(p, &["bisect", "start", "main", "feat~1"]));
    assert_eq!(crate::git::repo_operation(p), Some(RepoOp::Bisect));
    app.run_command(Command::GitAbortOperation);
    assert_eq!(crate::git::repo_operation(p), None, "{}", app.status);
}

/// #1356 / #989: mid-rebase, Continue, Commit, Commit & Push, and Skip each
/// conclude the rebase cleanly on the branch without leaving HEAD detached.
#[test]
fn rebase_continue_skip_and_commit_mid_rebase_finish_on_branch() {
    use crate::git::RepoOp;
    use crate::widgets::command_palette::Command;
    let tmp = diverged_repo();
    let p = tmp.path();
    assert!(git_succeeds(p, &["checkout", "-q", "feat"]));
    let orig_feat = git_stdout(p, &["rev-parse", "HEAD"]);
    let mut app = App::new(p.to_path_buf()).unwrap();

    // Continue finishes the resolved rebase on feat.
    assert!(!git_succeeds(p, &["rebase", "main"]));
    assert_eq!(
        crate::git::repo_operation(p),
        Some(RepoOp::Rebase { step: 1, total: 1 })
    );
    std::fs::write(p.join("f"), "resolved\n").unwrap();
    assert!(git_succeeds(p, &["add", "f"]));
    app.run_command(Command::GitContinueOperation);
    wait_for_git_net(&mut app);
    assert_eq!(crate::git::repo_operation(p), None, "{}", app.status);
    assert_eq!(git_stdout(p, &["symbolic-ref", "--short", "HEAD"]), "feat");
    assert_eq!(git_stdout(p, &["log", "--format=%s", "-2"]), "feat\nmain");

    // Committing mid-rebase continues the rebase.
    git_ok(p, &["reset", "-q", "--hard", &orig_feat]);
    assert!(!git_succeeds(p, &["rebase", "main"]));
    std::fs::write(p.join("f"), "resolved\n").unwrap();
    assert!(git_succeeds(p, &["add", "f"]));
    app.source_control.message = String::from("feat");
    app.commit_source_control();
    wait_for_git_net(&mut app);
    assert_eq!(crate::git::repo_operation(p), None, "{}", app.status);
    assert_eq!(git_stdout(p, &["symbolic-ref", "--short", "HEAD"]), "feat");

    // Commit & Push mid-rebase continues the rebase first.
    git_ok(p, &["reset", "-q", "--hard", &orig_feat]);
    assert!(!git_succeeds(p, &["rebase", "main"]));
    std::fs::write(p.join("f"), "resolved\n").unwrap();
    assert!(git_succeeds(p, &["add", "f"]));
    app.source_control.message = String::from("feat");
    app.commit_and_push_source_control();
    wait_for_git_net(&mut app);
    wait_for_git_net(&mut app);
    assert_eq!(crate::git::repo_operation(p), None, "{}", app.status);
    assert_eq!(git_stdout(p, &["symbolic-ref", "--short", "HEAD"]), "feat");

    // Skip drops the conflicting commit and finishes the rebase.
    git_ok(p, &["reset", "-q", "--hard", &orig_feat]);
    assert!(!git_succeeds(p, &["rebase", "main"]));
    app.run_command(Command::GitSkipOperation);
    wait_for_git_net(&mut app);
    assert_eq!(crate::git::repo_operation(p), None, "{}", app.status);
    assert_eq!(std::fs::read_to_string(p.join("f")).unwrap(), "mainline\n");
}

/// #1387 review: a commit whose hooks outlast a switch to another repository
/// reports there what it left undone. It neither pushes the repository now
/// shown nor continues the rebase behind the user's back.
#[test]
fn a_commit_finishing_after_a_repository_switch_runs_nothing_in_the_other_one() {
    use crate::git::RepoOp;
    let (_tmp, mut app, a, b) = scm_with_two_repositories();
    app.pin_scm_repository(a.clone());
    let a_root = app.scm_root();
    let gate = a_root.join(".git/go");
    let hook = a_root.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        "#!/bin/sh\nwhile [ ! -f .git/go ]; do sleep 0.02; done\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();

    std::fs::write(a_root.join("one"), "1").unwrap();
    git_ok(&a_root, &["add", "one"]);
    app.source_control.message = String::from("one");
    app.commit_and_push_source_control();
    app.pin_scm_repository(b.clone());
    std::fs::write(&gate, "").unwrap();
    wait_for_git_net(&mut app);
    assert!(app.status.contains("Push did not run"), "{}", app.status);
    assert_eq!(git_stdout(&a_root, &["log", "--format=%s", "-1"]), "one");

    // The same commit, with a rebase waiting for it.
    app.pin_scm_repository(a);
    let base = git_stdout(&a_root, &["rev-parse", "HEAD"]);
    std::fs::write(a_root.join("one"), "ours").unwrap();
    git_ok(&a_root, &["commit", "-q", "-a", "-m", "ours"]);
    git_ok(&a_root, &["branch", "other", &base]);
    git_ok(&a_root, &["checkout", "-q", "other"]);
    std::fs::write(a_root.join("one"), "theirs").unwrap();
    git_ok(&a_root, &["commit", "-q", "-a", "-m", "theirs"]);
    assert!(!git_succeeds(&a_root, &["rebase", "-"]));
    std::fs::write(a_root.join("one"), "both").unwrap();
    git_ok(&a_root, &["add", "one"]);
    std::fs::remove_file(&gate).unwrap();
    app.source_control.message = String::from("both");
    app.commit_and_push_source_control();
    app.pin_scm_repository(b);
    std::fs::write(&gate, "").unwrap();
    wait_for_git_net(&mut app);
    assert!(
        app.status.contains("rebase was not continued and Push"),
        "{}",
        app.status
    );
    assert!(matches!(
        crate::git::repo_operation(&a_root),
        Some(RepoOp::Rebase { .. })
    ));
}

/// #1647: mid-rebase HEAD names the branch being rebased in status pill and
/// Source Control (for both merge and apply backends), while plain detached
/// HEAD and rebasing a detached HEAD still show the commit hash.
#[test]
fn rebase_names_rebasing_branch_while_detached_head_shows_hash() {
    let tmp = diverged_repo();
    let p = tmp.path();
    assert!(git_succeeds(p, &["checkout", "-q", "feat"]));
    for rebase in [&["rebase", "main"][..], &["rebase", "--apply", "main"][..]] {
        assert!(!git_succeeds(p, rebase), "the rebase must conflict");
        let st = crate::git::query(p);
        assert_eq!(st.head_label(), "feat", "{rebase:?}");
        let pill: String = git_status_spans(&st, crate::theme::Theme::default())
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert!(pill.contains("feat | REBASING 1/1"), "{rebase:?}: {pill}");
        let mut panel = crate::widgets::source_control::SourceControlPanel::new();
        panel.set_status(st, Vec::new());
        let area = ratatui::layout::Rect::new(0, 0, 60, 12);
        let mut buf = ratatui::buffer::Buffer::empty(area);
        panel.draw(&crate::widgets::view_cx::ViewCx::default(), area, &mut buf);
        let panel_text: String = (0..area.height)
            .flat_map(|y| (0..area.width).map(move |x| (x, y)))
            .map(|xy| buf[xy].symbol())
            .collect();
        assert!(panel_text.contains("feat"), "{rebase:?}: {panel_text}");
        assert!(git_succeeds(p, &["rebase", "--abort"]));
    }

    assert!(git_succeeds(p, &["checkout", "-q", "--detach", "feat"]));
    let short = git_stdout(p, &["rev-parse", "--short", "HEAD"]);
    assert_eq!(crate::git::query(p).head_label(), short);
    assert!(!git_succeeds(p, &["rebase", "main"]));
    let onto = git_stdout(p, &["rev-parse", "--short", "HEAD"]);
    assert_eq!(crate::git::query(p).head_label(), onto);
    assert!(git_succeeds(p, &["rebase", "--abort"]));
    assert!(git_succeeds(p, &["checkout", "-q", "main"]));
    assert_eq!(crate::git::query(p).head_label(), "main");
}

/// A committed repo whose `main` tracks `<remote>/main` in a bare repo, for
/// each named remote, then a local branch `topic` with one more commit and
/// no upstream (#1245).
fn unpublished_topic_repo(remotes: &[&str]) -> (tempfile::TempDir, Vec<tempfile::TempDir>) {
    let tmp = make_committed_repo();
    let bares: Vec<_> = remotes
        .iter()
        .map(|name| {
            let bare = tempfile::tempdir().unwrap();
            git_stdout(bare.path(), &["init", "-q", "--bare", "-b", "main"]);
            git_stdout(
                tmp.path(),
                &["remote", "add", name, bare.path().to_str().unwrap()],
            );
            git_stdout(tmp.path(), &["push", "-q", "-u", name, "main"]);
            bare
        })
        .collect();
    git_stdout(tmp.path(), &["checkout", "-q", "-b", "topic"]);
    std::fs::write(tmp.path().join("seed.txt"), b"two\n").unwrap();
    git_stdout(tmp.path(), &["commit", "-qam", "two"]);
    (tmp, bares)
}

/// #1245 / #858: Push, Commit & Push, and Sync on unpublished branches each
/// publish to `origin` with upstream tracking instead of failing on missing
/// upstream.
#[test]
fn push_commit_and_push_and_sync_publish_unpublished_branches() {
    let (tmp, bares) = unpublished_topic_repo(&["origin"]);
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();

    // Push publishes `topic`.
    app.push_source_control();
    wait_for_git_net(&mut app);
    assert!(!app.source_control.commit_feedback_is_error);
    assert!(
        app.status.contains("published topic to origin"),
        "{}",
        app.status
    );
    assert_eq!(
        git_stdout(tmp.path(), &["rev-parse", "--abbrev-ref", "topic@{u}"]),
        "origin/topic"
    );
    assert_eq!(
        git_stdout(bares[0].path(), &["rev-parse", "topic"]),
        git_stdout(tmp.path(), &["rev-parse", "HEAD"])
    );

    // Commit & Push on a new unpublished branch commits then publishes.
    git_ok(tmp.path(), &["checkout", "-q", "-b", "topic2"]);
    std::fs::write(tmp.path().join("seed.txt"), b"three\n").unwrap();
    app.source_control.message = String::from("three");
    app.commit_and_push_source_control();
    wait_for_git_net(&mut app);
    assert!(!app.source_control.commit_feedback_is_error);
    assert_eq!(
        git_stdout(tmp.path(), &["log", "-1", "--format=%s"]),
        "three"
    );
    assert_eq!(
        git_stdout(bares[0].path(), &["rev-parse", "topic2"]),
        git_stdout(tmp.path(), &["rev-parse", "HEAD"])
    );

    // Sync on a new unpublished branch publishes without failing on pull.
    git_ok(tmp.path(), &["checkout", "-q", "-b", "topic3"]);
    app.sync_source_control();
    wait_for_git_net(&mut app);
    assert!(!app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.status,
        "Synced: pulled: nothing, branch not published yet | pushed: published topic3 to origin"
    );
    assert_eq!(
        git_stdout(tmp.path(), &["rev-parse", "--abbrev-ref", "topic3@{u}"]),
        "origin/topic3"
    );
    assert_eq!(
        git_stdout(bares[0].path(), &["rev-parse", "topic3"]),
        git_stdout(tmp.path(), &["rev-parse", "HEAD"])
    );
}

/// #1245: Push refuses to guess with multiple non-origin remotes or with no
/// remote at all, while Sync on an already-tracked branch still pulls first.
#[test]
fn push_refuses_ambiguous_or_missing_remotes_and_sync_pulls_tracked_branch() {
    let (tmp, bares) = unpublished_topic_repo(&["alpha", "beta"]);
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.push_source_control();
    wait_for_git_net(&mut app);
    assert!(app.source_control.commit_feedback_is_error);
    assert!(app.status.contains("remote.pushDefault"), "{}", app.status);
    for bare in &bares {
        assert_eq!(git_stdout(bare.path(), &["branch", "--list", "topic"]), "");
    }
    assert_eq!(
        git_stdout(tmp.path(), &["rev-parse", "--abbrev-ref", "topic@{u}"]),
        ""
    );

    let (tmp, _) = unpublished_topic_repo(&[]);
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.push_source_control();
    wait_for_git_net(&mut app);
    assert!(app.source_control.commit_feedback_is_error);
    assert!(app.status.contains("no remote"), "{}", app.status);

    let (tmp, bares) = unpublished_topic_repo(&["origin"]);
    git_stdout(tmp.path(), &["checkout", "-q", "main"]);
    let other = tempfile::tempdir().unwrap();
    git_stdout(
        other.path(),
        &[
            "clone",
            "-q",
            "-b",
            "main",
            bares[0].path().to_str().unwrap(),
            ".",
        ],
    );
    git_stdout(other.path(), &["config", "user.email", "a@b"]);
    git_stdout(other.path(), &["config", "user.name", "a"]);
    std::fs::write(other.path().join("theirs.txt"), b"theirs\n").unwrap();
    git_stdout(other.path(), &["add", "theirs.txt"]);
    git_stdout(other.path(), &["commit", "-qm", "theirs"]);
    git_stdout(other.path(), &["push", "-q", "origin", "main"]);
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.sync_source_control();
    wait_for_git_net(&mut app);
    assert!(
        app.status.starts_with("Synced: pulled: Fast-forward"),
        "{}: {:?}",
        app.status,
        app.source_control.commit_feedback
    );
    assert!(tmp.path().join("theirs.txt").exists());
    assert_eq!(
        git_stdout(bares[0].path(), &["branch", "--list", "topic"]),
        ""
    );
}

/// Staging and unstaging a single entry, staging a porcelain-quoted filename
/// with spaces, and Stage All / Unstage All round-trip every change cleanly.
#[test]
fn stage_unstage_entry_all_and_space_filename_round_trip() {
    use crate::git::{ChangeKind, ChangeSection};
    let tmp = make_committed_repo();
    std::fs::write(tmp.path().join("seed.txt"), b"changed\n").unwrap();
    std::fs::write(tmp.path().join("fresh.txt"), b"new\n").unwrap();
    std::fs::write(tmp.path().join("linked_list copy.py"), b"x\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    assert!(
        wait_for_changes(&mut app, |a| a.source_control.entries.len() >= 3),
        "preconditions: all three files must show as changes"
    );
    assert!(
        !app.source_control
            .entries
            .iter()
            .any(|e| e.path.starts_with('"') || e.path.ends_with('"')),
        "no entry's path may still carry the porcelain quoting wrapper"
    );

    // Stage then unstage a single modified entry.
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt" && e.kind == ChangeKind::Modified)
        .unwrap();
    app.stage_source_control_entry(idx);
    assert!(
        wait_for_changes(&mut app, |a| a
            .source_control
            .entries
            .iter()
            .any(|e| e.path == "seed.txt" && e.kind == ChangeKind::StagedModified)),
        "saw {:?}",
        app.source_control.entries,
    );
    let staged_idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt" && e.kind == ChangeKind::StagedModified)
        .unwrap();
    app.unstage_source_control_entry(staged_idx);
    assert!(
        wait_for_changes(&mut app, |a| a
            .source_control
            .entries
            .iter()
            .any(|e| e.path == "seed.txt" && e.kind == ChangeKind::Modified)),
        "saw {:?}",
        app.source_control.entries,
    );

    // Staging a filename with spaces succeeds after porcelain dequoting.
    let space_idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "linked_list copy.py")
        .unwrap();
    app.stage_source_control_entry(space_idx);
    assert!(
        wait_for_changes(&mut app, |a| a
            .source_control
            .entries
            .iter()
            .any(
                |e| e.path == "linked_list copy.py" && e.kind.section() == ChangeSection::Staged
            )),
        "saw status={:?}",
        app.status,
    );

    // Stage All then Unstage All round-trips every entry.
    app.stage_all_source_control();
    assert!(
        wait_for_changes(&mut app, |a| !a.source_control.entries.is_empty()
            && a.source_control
                .entries
                .iter()
                .all(|e| e.kind.section() == ChangeSection::Staged)),
        "saw {:?}",
        app.source_control.entries,
    );
    app.unstage_all_source_control();
    assert!(
        wait_for_changes(&mut app, |a| !a.source_control.entries.is_empty()
            && a.source_control
                .entries
                .iter()
                .all(|e| e.kind.section() != ChangeSection::Staged)),
        "saw {:?}",
        app.source_control.entries,
    );
}

/// Discarding a modified entry, an untracked entry, or all changes always
/// arms confirmation first without touching disk, cancels cleanly, and
/// restores HEAD or deletes untracked files once confirmed.
#[test]
fn discard_entry_and_discard_all_confirm_cancel_and_apply() {
    let tmp = make_committed_repo();
    let seed = tmp.path().join("seed.txt");
    let scratch = tmp.path().join("scratch.txt");
    std::fs::write(&seed, b"changed\n").unwrap();
    std::fs::write(&scratch, b"untracked\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    assert!(wait_for_changes(&mut app, |a| a
        .source_control
        .entries
        .iter()
        .any(|e| e.path == "seed.txt")
        && a.source_control.entries.iter().any(|e| e.path
            == "scratch.txt"
            && e.kind == crate::git::ChangeKind::Untracked)));

    // Request discard arms modal without touching disk; cancel clears it safely.
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt")
        .unwrap();
    app.request_discard_source_control_entry(idx);
    assert!(app.pending_discard.is_some());
    assert_eq!(std::fs::read_to_string(&seed).unwrap(), "changed\n");
    app.cancel_pending_discard();
    assert!(app.pending_discard.is_none());
    assert_eq!(std::fs::read_to_string(&seed).unwrap(), "changed\n");

    // Confirming discard on a Modified file restores HEAD content.
    app.request_discard_source_control_entry(idx);
    app.confirm_pending_discard();
    assert!(app.pending_discard.is_none());
    assert_eq!(std::fs::read_to_string(&seed).unwrap(), "seed\n");

    // Confirming discard on an Untracked file deletes it from disk.
    let scratch_idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "scratch.txt")
        .unwrap();
    app.request_discard_source_control_entry(scratch_idx);
    assert!(matches!(
        app.pending_discard.as_ref(),
        Some(pd) if pd.untracked
    ));
    app.confirm_pending_discard();
    assert!(!scratch.exists());

    // Discard All requires confirmation then reverts tracked changes.
    std::fs::write(&seed, b"dirty edit\n").unwrap();
    assert!(wait_for_changes(&mut app, |a| a
        .source_control
        .entries
        .iter()
        .any(|e| e.path == "seed.txt")));
    app.request_discard_all_source_control();
    assert!(app.pending_discard_all);
    assert_eq!(std::fs::read_to_string(&seed).unwrap(), "dirty edit\n");
    app.confirm_pending_discard_all();
    assert!(!app.pending_discard_all);
    assert!(
        wait_for_changes(&mut app, |_| std::fs::read_to_string(&seed)
            .map(|s| !s.contains("dirty edit"))
            .unwrap_or(false)),
        "after confirming, the tracked edit must be reverted to HEAD"
    );
}

/// Clicking the inline discard icon on a selected unstaged row arms the
/// confirmation modal without touching disk, and clicking the stage icon
/// stages that entry.
#[test]
fn clicking_row_discard_and_stage_icons_on_selected_entry() {
    let tmp = make_committed_repo();
    std::fs::write(tmp.path().join("seed.txt"), b"changed\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    wait_for_changes(&mut app, |a| {
        a.source_control
            .entries
            .iter()
            .any(|e| e.path == "seed.txt")
    });
    app.set_sidebar_view(SidebarView::SourceControl);
    draw(&mut app, 80, 30);
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt")
        .unwrap();
    app.source_control.selected_change = Some(idx);
    draw(&mut app, 80, 30);
    let actions = app
        .source_control
        .last_row_actions
        .expect("selected unstaged row must expose action rects");

    left_click(&mut app, actions.discard.x, actions.discard.y);
    assert!(app.pending_discard.is_some());
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("seed.txt")).unwrap(),
        "changed\n"
    );
    app.cancel_pending_discard();

    left_click(&mut app, actions.stage.x, actions.stage.y);
    assert!(
        wait_for_changes(&mut app, |a| a
            .source_control
            .entries
            .iter()
            .any(
                |e| e.path == "seed.txt" && e.kind == crate::git::ChangeKind::StagedModified
            )),
        "clicking the stage cell must run `git add` against that entry"
    );
}

/// In the Source Control pane, Cmd+S stages only a single selected row when
/// one is selected, Cmd+A selects all rows, and Cmd+S routed through
/// `handle_key` dispatches to Source Control (not editor save) to stage every
/// multi-selected entry.
#[test]
fn cmd_a_and_cmd_s_selection_staging_through_handle_key() {
    use crate::git::{ChangeKind, ChangeSection};
    let tmp = make_committed_repo();
    std::fs::write(tmp.path().join("seed.txt"), b"changed\n").unwrap();
    std::fs::write(tmp.path().join("scratch.txt"), b"new\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    wait_for_changes(&mut app, |a| a.source_control.entries.len() >= 2);
    app.set_sidebar_view(SidebarView::SourceControl);

    // Single selection stages only that row.
    let scratch_idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "scratch.txt")
        .unwrap();
    app.source_control.multi_selection.clear();
    app.source_control.multi_selection.insert(scratch_idx);
    app.source_control.selected_change = Some(scratch_idx);
    app.handle_source_control_key(key(KeyCode::Char('s'), KeyModifiers::SUPER));
    assert!(wait_for_changes(&mut app, |a| a
        .source_control
        .entries
        .iter()
        .any(
            |e| e.path == "scratch.txt" && e.kind.section() == ChangeSection::Staged
        )));
    assert!(
        app.source_control
            .entries
            .iter()
            .any(|e| e.path == "seed.txt" && e.kind == ChangeKind::Modified),
        "seed.txt must remain unstaged"
    );

    // Reset, select all via Cmd+A, and stage every row via handle_key(Cmd+S).
    app.unstage_all_source_control();
    assert!(wait_for_changes(&mut app, |a| a
        .source_control
        .entries
        .len()
        >= 2
        && a.source_control
            .entries
            .iter()
            .all(|e| e.kind.section() != ChangeSection::Staged)));
    let n = app.source_control.entries.len();
    app.handle_source_control_key(key(KeyCode::Char('a'), KeyModifiers::SUPER));
    assert_eq!(app.source_control.multi_selection.len(), n);
    app.handle_key(key(KeyCode::Char('s'), KeyModifiers::SUPER))
        .unwrap();
    assert!(
        wait_for_changes(&mut app, |a| !a.source_control.entries.is_empty()
            && a.source_control
                .entries
                .iter()
                .all(|e| e.kind.section() == ChangeSection::Staged)),
        "Cmd+S through handle_key must stage every multi-selected entry; saw {:?}",
        app.source_control.entries,
    );
}

/// #871: `seed.txt` changed and `scratch.txt` untracked, Source Control
/// open on them.
fn scm_with_two_changes() -> (tempfile::TempDir, App) {
    let tmp = make_committed_repo();
    std::fs::write(tmp.path().join("seed.txt"), b"changed\n").unwrap();
    std::fs::write(tmp.path().join("scratch.txt"), b"new\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    wait_for_changes(&mut app, |a| a.source_control.entries.len() >= 2);
    app.set_sidebar_view(SidebarView::SourceControl);
    (tmp, app)
}

fn scm_kind_of(app: &App, path: &str) -> Option<crate::git::ChangeKind> {
    let entries = &app.source_control.entries;
    entries.iter().find(|e| e.path == path).map(|e| e.kind)
}

/// The open menu's label at the keyboard's row, on the level it is on.
fn scm_menu_cursor(app: &App) -> String {
    let menu = app.context_menu.as_ref().expect("a menu is open");
    let entry = match menu.open_submenu.and_then(|i| menu.items.get(i)) {
        Some(MenuEntry::Submenu { items, .. }) => items.get(menu.submenu_selected),
        _ => menu.items.get(menu.selected),
    };
    match entry {
        Some(MenuEntry::Item { label, .. } | MenuEntry::Submenu { label, .. }) => label.clone(),
        other => panic!("the cursor is on {other:?}"),
    }
}

fn scm_actions_menu_open(app: &App) -> bool {
    app.context_menu
        .as_ref()
        .is_some_and(|m| matches!(m.look, MenuLook::ScmActions { .. }))
}

/// #871: Cmd+K Shift+A opens the keyed actions menu and Enter runs a row,
/// keyboard arrows/Enter/Esc open and close fly-outs, clicking `⋯` opens
/// unkeyed until a key and toggles closed on re-click, clicking a fly-out row
/// runs it, and hiding or switching away from Source Control closes the menu.
#[test]
fn scm_actions_menu_keyboard_flyouts_mouse_clicks_and_auto_close() {
    let (_tmp, mut app) = scm_with_two_changes();

    // Cmd+K Shift+A from Explorer/Editor opens keyed actions menu and Enter runs row.
    app.set_sidebar_view(SidebarView::Explorer);
    app.focus_pane(Pane::Editor);
    press(&mut app, KeyCode::Char('k'), KeyModifiers::SUPER);
    press(&mut app, KeyCode::Char('A'), KeyModifiers::SHIFT);
    assert_eq!(app.sidebar_view, SidebarView::SourceControl);
    assert!(scm_actions_menu_open(&app));
    assert!(app.context_menu.as_ref().unwrap().keyed);
    draw(&mut app, 120, 40);
    assert!(scm_actions_menu_open(&app), "drawn, it stays open");
    assert_eq!(scm_menu_cursor(&app), "Pull");
    for _ in 0..3 {
        press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    }
    assert_eq!(scm_menu_cursor(&app), "Checkout to");
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.context_menu.is_none());
    assert!(app.branch_picker.is_some());
    app.branch_picker = None;

    // Keyboard fly-out open/close via Right/Left/Enter/Esc.
    app.open_scm_actions_menu_from_keyboard();
    draw(&mut app, 120, 40);
    for _ in 0..5 {
        press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    }
    assert_eq!(scm_menu_cursor(&app), "Commit", "Down steps over separator");
    press(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(scm_menu_cursor(&app), "Commit", "the fly-out's first row");
    assert!(app.context_menu.as_ref().unwrap().open_submenu.is_some());
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(scm_menu_cursor(&app), "Commit Staged");
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert!(app.context_menu.as_ref().unwrap().open_submenu.is_none());
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.context_menu.as_ref().unwrap().open_submenu.is_some());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(scm_actions_menu_open(&app), "Esc closes the fly-out first");
    assert!(app.context_menu.as_ref().unwrap().open_submenu.is_none());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.context_menu.is_none());

    // Clicking `⋯` opens unkeyed, first key reveals highlight, second click closes.
    draw(&mut app, 120, 40);
    let more = app.source_control.header_more_btn;
    assert!(more.width > 0);
    left_click(&mut app, more.x, more.y);
    assert!(scm_actions_menu_open(&app));
    assert!(!app.context_menu.as_ref().unwrap().keyed);
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert!(app.context_menu.as_ref().unwrap().keyed);
    assert_eq!(scm_menu_cursor(&app), "Pull");
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(scm_menu_cursor(&app), "Push");
    draw(&mut app, 120, 40);
    left_click(&mut app, more.x, more.y);
    assert!(app.context_menu.is_none(), "second click on ⋯ closes it");

    // Clicking a submenu row opens its fly-out, and clicking a fly-out item runs it.
    left_click(&mut app, more.x, more.y);
    draw(&mut app, 120, 40);
    let branch = app
        .context_menu
        .as_ref()
        .unwrap()
        .items
        .iter()
        .position(|e| matches!(e, MenuEntry::Submenu { label, .. } if label == "Branch"))
        .unwrap();
    let row = app.scm_menu_layout().unwrap().top.row(branch).unwrap();
    left_click(&mut app, row.x + 2, row.y);
    assert_eq!(
        app.context_menu.as_ref().unwrap().open_submenu,
        Some(branch)
    );
    draw(&mut app, 120, 40);
    let (_, fly_out) = app.scm_menu_layout().unwrap().fly_out.unwrap();
    let rename = fly_out.row(2).unwrap();
    left_click(&mut app, rename.x + 2, rename.y);
    assert!(app.context_menu.is_none());
    assert!(app.input_prompt.is_some());
    app.input_prompt = None;

    // Menu closes when the sidebar hides or switches to another view.
    app.open_scm_actions_menu_from_keyboard();
    draw(&mut app, 120, 40);
    assert!(scm_actions_menu_open(&app));
    app.show_tree = false;
    draw(&mut app, 120, 40);
    assert!(app.context_menu.is_none(), "the side bar hid");
    app.open_scm_actions_menu_from_keyboard();
    assert!(app.show_tree, "the keyboard brings the side bar back");
    draw(&mut app, 120, 40);
    assert!(scm_actions_menu_open(&app));
    app.sidebar_view = SidebarView::Explorer;
    draw(&mut app, 120, 40);
    assert!(app.context_menu.is_none(), "another view took the side bar");
}

/// #871 review: on short terminals, both the Source Control actions menu and
/// the Commit dropdown scroll their window to keep the keyboard's row visible
/// and hit-testable on screen.
#[test]
fn short_terminal_scrolls_actions_menu_and_commit_dropdown_to_keyboard_row() {
    let (_tmp, mut app) = scm_with_two_changes();

    app.open_scm_actions_menu_from_keyboard();
    draw(&mut app, 120, 12);
    let layout = app.scm_menu_layout().expect("the menu is drawn");
    assert!(layout.top.shown() < layout.rows.len());
    press(&mut app, KeyCode::End, KeyModifiers::NONE);
    assert_eq!(scm_menu_cursor(&app), "Show Git Output");
    let buf = draw_buffer(&mut app, 120, 12);
    let selected = app.context_menu.as_ref().unwrap().selected;
    let row = app
        .scm_menu_layout()
        .and_then(|l| l.top.row(selected))
        .expect("the keyboard's row is drawn");
    let text: String = (row.x..row.right())
        .map(|x| buf[(x, row.y)].symbol().to_string())
        .collect();
    assert!(text.contains("Show Git Output"), "{text:?}");
    assert_eq!(
        app.scm_menu_layout()
            .and_then(|l| l.top.row_at(row.x + 2, row.y)),
        Some(selected)
    );
    press(&mut app, KeyCode::Home, KeyModifiers::NONE);
    draw(&mut app, 120, 12);
    assert!(app.scm_menu_layout().and_then(|l| l.top.row(0)).is_some());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    app.open_commit_actions_menu_from_keyboard();
    draw(&mut app, 120, 18);
    let layout = app.scm_menu_layout().expect("the dropdown is drawn");
    assert!(layout.top.shown() < layout.rows.len());
    press(&mut app, KeyCode::End, KeyModifiers::NONE);
    assert!(scm_menu_cursor(&app).starts_with("View Changes vs "));
    let buf = draw_buffer(&mut app, 120, 18);
    let selected = app.context_menu.as_ref().unwrap().selected;
    let row = app
        .scm_menu_layout()
        .and_then(|l| l.top.row(selected))
        .expect("the keyboard's row is drawn");
    let text: String = (row.x..row.right())
        .map(|x| buf[(x, row.y)].symbol().to_string())
        .collect();
    assert!(text.contains("View Changes vs "), "{text:?}");
}

fn commit_dropdown_open(app: &App) -> bool {
    app.context_menu
        .as_ref()
        .is_some_and(|m| m.look == MenuLook::CommitActions)
}

/// #871: Cmd+K Shift+C opens the keyed Commit dropdown from Editor or
/// non-shell panel tabs (while keeping last-command copy inside Terminal),
/// and clicking `▾`, a row, Esc, or outside behaves consistently.
#[test]
fn commit_dropdown_shortcuts_terminal_guard_and_mouse_interactions() {
    let (_tmp, mut app) = scm_with_two_changes();

    // Cmd+K Shift+C from Explorer/Editor opens keyed dropdown and Enter runs a row.
    app.set_sidebar_view(SidebarView::Explorer);
    app.focus_pane(Pane::Editor);
    press(&mut app, KeyCode::Char('k'), KeyModifiers::SUPER);
    press(&mut app, KeyCode::Char('C'), KeyModifiers::SHIFT);
    assert_eq!(app.sidebar_view, SidebarView::SourceControl);
    assert!(commit_dropdown_open(&app));
    assert!(app.context_menu.as_ref().unwrap().keyed);
    draw(&mut app, 120, 40);
    assert!(commit_dropdown_open(&app));
    assert_eq!(scm_menu_cursor(&app), "Commit & Push");
    for _ in 0..4 {
        press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    }
    assert_eq!(scm_menu_cursor(&app), "Checkout / Create Branch");
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.context_menu.is_none());
    assert!(app.branch_picker.is_some());
    app.branch_picker = None;

    // Click on `▾` opens unkeyed, re-click closes, Esc closes, clicking row runs it.
    draw(&mut app, 120, 40);
    let caret = app.source_control.last_commit_caret_area;
    assert!(caret.width > 0);
    left_click(&mut app, caret.x, caret.y);
    assert!(commit_dropdown_open(&app));
    assert!(!app.context_menu.as_ref().unwrap().keyed);
    draw(&mut app, 120, 40);
    left_click(&mut app, caret.x, caret.y);
    assert!(app.context_menu.is_none());
    draw(&mut app, 120, 40);
    assert!(app.context_menu.is_none());
    left_click(&mut app, caret.x, caret.y);
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.context_menu.is_none());
    left_click(&mut app, caret.x, caret.y);
    draw(&mut app, 120, 40);
    let row = app.scm_menu_layout().unwrap().top.row(4).unwrap();
    left_click(&mut app, row.x + 2, row.y);
    assert!(app.context_menu.is_none());
    assert!(app.branch_picker.is_some());
    app.branch_picker = None;

    // Click outside closes the dropdown and still dispatches to the target control.
    left_click(&mut app, caret.x, caret.y);
    draw(&mut app, 120, 40);
    assert!(commit_dropdown_open(&app));
    let refresh = app.source_control.header_refresh_btn;
    assert!(refresh.width > 0);
    left_click(&mut app, refresh.x, refresh.y);
    assert!(app.context_menu.is_none());
    assert_eq!(app.status, "Refreshed Source Control");

    // In the shell terminal, Cmd+K Shift+C keeps copying last command output.
    app.focus_pane(Pane::Terminal);
    press(&mut app, KeyCode::Char('k'), KeyModifiers::SUPER);
    press(&mut app, KeyCode::Char('C'), KeyModifiers::SHIFT);
    assert!(app.context_menu.is_none());
    assert_eq!(app.status, "No finished commands yet");

    // On non-shell bottom panel tabs (e.g. Problems), Cmd+K Shift+C opens dropdown.
    app.set_bottom_panel_tab(BottomPanelTab::Problems);
    assert!(app.focus == Pane::Terminal);
    press(&mut app, KeyCode::Char('k'), KeyModifiers::SUPER);
    press(&mut app, KeyCode::Char('C'), KeyModifiers::SHIFT);
    assert!(commit_dropdown_open(&app), "{}", app.status);
}

#[test]
fn git_feedback_leaves_changes_accessible_with_commits_expanded() {
    let (tmp, mut app) = scm_with_two_changes();
    let history = crate::git::layout_graph(crate::git::commit_graph(tmp.path(), 1));
    app.commit_graph.set_rows(vec![history[0].clone(); 30]);
    app.source_control.commit_feedback = Some(format!("pushed: {}", "long-branch-name".repeat(8)));
    assert!(app.source_control.focus_list());
    draw(&mut app, 110, 36);

    assert!(app.commit_graph.last_area.height > 2);
    let actions = app
        .source_control
        .last_row_actions
        .expect("selected change is visible");
    assert_eq!(
        app.source_control.entries[actions.entry_idx].path,
        "seed.txt"
    );
    assert_eq!(
        app.source_control
            .click_stage_action(actions.stage.x, actions.stage.y),
        Some(actions.entry_idx)
    );
    let refresh = app.source_control.header_refresh_btn;
    left_click(&mut app, refresh.x, refresh.y);
    assert!(app.source_control.commit_feedback.is_none());
}

/// #871 step 4: Source Control with `seed.txt` modified and `scratch.txt`
/// new, and `seed.txt` open in the editor with the editor focused.
fn scm_with_seed_open() -> (tempfile::TempDir, App) {
    let (tmp, mut app) = scm_with_two_changes();
    assert!(app.open_file_at_launch(&tmp.path().join("seed.txt")));
    app.focus_pane(Pane::Editor);
    (tmp, app)
}

fn staged_names(tmp: &tempfile::TempDir) -> String {
    git_stdout(tmp.path(), &["diff", "--cached", "--name-only"])
}

/// Run a *Git: … Changes* command and wait for its read of the changes to
/// land and the command to act (#871).
fn run_git_file_command(app: &mut App, command: crate::widgets::command_palette::Command) {
    app.run_command(command);
    settle_git_file_commands(app);
}

/// Drain the *Git: … Changes* commands until none is reading and none can
/// start: the queue is empty, or a discard is asking first.
fn settle_git_file_commands(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        app.drain_git_file_lookup();
        let idle = app.git_file_lookup.is_none()
            && (app.git_file_queue.is_empty() || app.pending_discard.is_some());
        if idle {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "the read lands");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// #871 step 4: Git file commands (Stage, Unstage, Discard, Open Changes) act
/// on the open editor file, report clearly when nothing applies, and act on
/// the selected row when the Source Control change list holds focus.
#[test]
fn git_file_commands_act_on_open_file_list_row_and_report_noops() {
    use crate::widgets::command_palette::Command;
    let (tmp, mut app) = scm_with_seed_open();

    // Unstage on an unstaged file says why it did nothing.
    run_git_file_command(&mut app, Command::GitUnstageChanges);
    assert_eq!(app.status, "No staged changes in seed.txt");

    // Stage and Unstage act on the open file only.
    run_git_file_command(&mut app, Command::GitStageChanges);
    assert_eq!(staged_names(&tmp).trim(), "seed.txt", "{}", app.status);
    assert!(wait_for_changes(&mut app, |a| a
        .source_control
        .entries
        .iter()
        .any(
            |e| e.path == "seed.txt" && e.kind.section() == crate::git::ChangeSection::Staged
        )));
    run_git_file_command(&mut app, Command::GitUnstageChanges);
    assert_eq!(staged_names(&tmp).trim(), "", "{}", app.status);
    assert!(git_stdout(tmp.path(), &["status", "--porcelain"]).contains("?? scratch.txt"));

    // Discard asks first and Open Changes opens the diff.
    run_git_file_command(&mut app, Command::GitDiscardChanges);
    let pending = app.pending_discard.as_ref().expect("Discard asks first");
    assert_eq!(pending.rel_path, "seed.txt");
    app.pending_discard = None;
    run_git_file_command(&mut app, Command::GitOpenChanges);
    let diff = app
        .editor
        .diff
        .as_ref()
        .expect("Open Changes opens the diff");
    assert!(diff.right_path.ends_with("seed.txt"));

    // Clean file has nothing to stage.
    std::fs::write(tmp.path().join("clean.txt"), "same\n").unwrap();
    assert!(git_succeeds(tmp.path(), &["add", "clean.txt"]));
    assert!(git_succeeds(tmp.path(), &["commit", "-q", "-m", "clean"]));
    assert!(app.open_file_at_launch(&tmp.path().join("clean.txt")));
    app.focus_pane(Pane::Editor);
    run_git_file_command(&mut app, Command::GitStageChanges);
    assert_eq!(app.status, "No changes in clean.txt");
    assert_eq!(staged_names(&tmp).trim(), "");

    // With the change list focused, Stage acts on the selected list row.
    app.set_sidebar_view(SidebarView::SourceControl);
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::List);
    let scratch = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "scratch.txt")
        .unwrap();
    app.source_control.selected_change = Some(scratch);
    app.run_command(Command::GitStageChanges);
    assert_eq!(staged_names(&tmp).trim(), "scratch.txt", "{}", app.status);
}

/// #871 (review of #2732): Git file commands read changes before Source
/// Control opens, stage deleted files from their `/dev/null` diff view, and
/// act in the repository root their read discovered even from a subdir
/// workspace before startup status arrives.
#[test]
fn git_file_commands_work_before_scm_opens_on_deleted_views_and_in_subdirs() {
    use crate::widgets::command_palette::Command;

    // Works before Source Control has ever loaded entries.
    let tmp = make_committed_repo();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    assert!(wait_for_changes(&mut app, |a| a.git.status().in_repo));
    std::fs::write(tmp.path().join("seed.txt"), b"changed\n").unwrap();
    assert!(app.open_file_at_launch(&tmp.path().join("seed.txt")));
    app.focus_pane(Pane::Editor);
    assert!(app.source_control.entries.is_empty());
    run_git_file_command(&mut app, Command::GitStageChanges);
    assert_eq!(staged_names(&tmp).trim(), "seed.txt", "{}", app.status);

    // Acts on a deleted file's `/dev/null` diff view.
    let tmp = make_committed_repo();
    std::fs::remove_file(tmp.path().join("seed.txt")).unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    assert!(wait_for_changes(&mut app, |a| !a
        .source_control
        .entries
        .is_empty()));
    app.set_sidebar_view(SidebarView::SourceControl);
    let row = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt")
        .expect("the deletion is listed");
    app.open_source_control_entry(row);
    let diff = app.editor.diff.as_ref().expect("the deletion's view");
    assert_eq!(diff.right_path, Path::new("/dev/null"));
    app.focus_pane(Pane::Editor);
    run_git_file_command(&mut app, Command::GitStageChanges);
    assert_eq!(
        git_stdout(tmp.path(), &["diff", "--cached", "--name-status"]).trim(),
        "D\tseed.txt",
        "{}",
        app.status
    );

    // Acts in the discovered repository root from a subdir workspace before first status.
    let tmp = make_committed_repo();
    let sub = tmp.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("f.txt"), b"one\n").unwrap();
    assert!(git_succeeds(tmp.path(), &["add", "sub/f.txt"]));
    assert!(git_succeeds(tmp.path(), &["commit", "-q", "-m", "sub"]));
    std::fs::write(sub.join("f.txt"), b"two\n").unwrap();
    let mut app = App::new(sub.clone()).unwrap();
    assert!(app.open_file_at_launch(&sub.join("f.txt")));
    app.focus_pane(Pane::Editor);
    assert_eq!(app.git.status().repo_root, None);
    run_git_file_command(&mut app, Command::GitStageChanges);
    assert_eq!(staged_names(&tmp).trim(), "sub/f.txt", "{}", app.status);
}

/// #871 (review of #2732): a workspace opened through a symlink names its
/// files one way and git names its root the other (macOS's `/var` is
/// `/private/var`); the commands found every file outside the repository.
#[cfg(unix)]
#[test]
fn git_file_commands_find_the_file_through_a_symlinked_folder() {
    use crate::widgets::command_palette::Command;
    let tmp = make_committed_repo();
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("through-a-link");
    std::os::unix::fs::symlink(tmp.path(), &link).unwrap();
    std::fs::write(tmp.path().join("seed.txt"), b"changed\n").unwrap();
    let mut app = App::new(link.clone()).unwrap();
    assert!(wait_for_changes(&mut app, |a| a.git.status().in_repo));
    assert!(app.open_file_at_launch(&link.join("seed.txt")));
    app.focus_pane(Pane::Editor);
    run_git_file_command(&mut app, Command::GitStageChanges);
    assert_eq!(staged_names(&tmp).trim(), "seed.txt", "{}", app.status);
}

/// #871 (review of #2732): a command run while another is still reading the
/// changes waits its turn; it replaced the first, which never ran.
#[test]
fn git_file_commands_run_while_one_is_reading_wait_their_turn() {
    use crate::widgets::command_palette::Command;
    let (tmp, mut app) = scm_with_seed_open();
    app.run_command(Command::GitStageChanges);
    assert!(
        app.git_file_lookup.is_some(),
        "Stage on seed.txt is reading"
    );
    assert!(app.open_file_at_launch(&tmp.path().join("scratch.txt")));
    app.focus_pane(Pane::Editor);
    run_git_file_command(&mut app, Command::GitStageChanges);
    let staged = staged_names(&tmp);
    assert!(
        staged.contains("seed.txt") && staged.contains("scratch.txt"),
        "both are staged: {staged:?} ({})",
        app.status
    );
}

/// #871 (review of #2732): a command waiting its turn does not run while a
/// discard is asking first. A second Discard replaced the question's file,
/// so answering yes discarded the wrong one; it now asks after the first is
/// answered.
#[test]
fn a_waiting_command_holds_while_a_discard_asks_first() {
    use crate::widgets::command_palette::Command;
    let (tmp, mut app) = scm_with_seed_open();
    app.run_command(Command::GitDiscardChanges);
    assert!(app.open_file_at_launch(&tmp.path().join("scratch.txt")));
    app.focus_pane(Pane::Editor);
    run_git_file_command(&mut app, Command::GitDiscardChanges);
    let asking = |app: &App| app.pending_discard.as_ref().map(|p| p.rel_path.clone());
    assert_eq!(asking(&app).as_deref(), Some("seed.txt"));
    for _ in 0..20 {
        app.drain_git_file_lookup();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        asking(&app).as_deref(),
        Some("seed.txt"),
        "the question stays on its own file"
    );
    app.confirm_pending_discard();
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("seed.txt")).unwrap(),
        git_stdout_untrimmed(tmp.path(), &["show", "HEAD:seed.txt"]),
        "yes discarded seed.txt"
    );
    assert!(
        tmp.path().join("scratch.txt").exists(),
        "scratch.txt is kept"
    );
    settle_git_file_commands(&mut app);
    assert_eq!(asking(&app).as_deref(), Some("scratch.txt"));
}

/// #871 (review of #2732): a command whose read is in flight when a discard
/// in the change list starts asking does not land behind the question. Its
/// Discard replaced the file the question was about, so yes deleted the
/// wrong one; it now reads again once the question is answered.
#[test]
fn a_command_reading_when_a_discard_asks_reads_again_after() {
    use crate::widgets::command_palette::Command;
    let (tmp, mut app) = scm_with_seed_open();
    app.run_command(Command::GitDiscardChanges);
    assert!(
        app.git_file_lookup.is_some(),
        "Discard on seed.txt is reading"
    );
    let scratch = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "scratch.txt")
        .expect("scratch.txt is listed");
    app.request_discard_source_control_entry(scratch);
    let asking = |app: &App| app.pending_discard.as_ref().map(|p| p.rel_path.clone());
    for _ in 0..20 {
        app.drain_git_file_lookup();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        asking(&app).as_deref(),
        Some("scratch.txt"),
        "the question stays on its own file"
    );
    app.confirm_pending_discard();
    assert!(
        !tmp.path().join("scratch.txt").exists(),
        "yes discarded scratch.txt"
    );
    assert_ne!(
        std::fs::read_to_string(tmp.path().join("seed.txt")).unwrap(),
        git_stdout_untrimmed(tmp.path(), &["show", "HEAD:seed.txt"]),
        "seed.txt is untouched"
    );
    settle_git_file_commands(&mut app);
    assert_eq!(asking(&app).as_deref(), Some("seed.txt"));
}

/// #871 (review of #2732): a command run while an earlier one waits its
/// turn joins the back of the line. Run between a discard's answer and the
/// next tick, Unstage started ahead of the Stage set aside for the question,
/// and the Stage then staged the whole file.
#[test]
fn a_command_run_while_one_waits_goes_behind_it() {
    use crate::widgets::command_palette::Command;
    let (tmp, mut app) = scm_with_seed_open();
    app.run_command(Command::GitStageChanges);
    let scratch = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "scratch.txt")
        .expect("scratch.txt is listed");
    app.request_discard_source_control_entry(scratch);
    app.drain_git_file_lookup();
    assert!(app.git_file_lookup.is_none(), "Stage is set aside");
    assert_eq!(app.git_file_queue.len(), 1);
    app.cancel_pending_discard();
    app.run_command(Command::GitUnstageChanges);
    settle_git_file_commands(&mut app);
    assert_eq!(app.status, "Unstaged seed.txt");
    assert_eq!(
        staged_names(&tmp).trim(),
        "",
        "Stage ran first, then Unstage"
    );
}

/// #871 step 5: a repository with `n` commits and a clean tree, Source
/// Control showing its COMMITS loaded and drawn at 120x40.
fn scm_with_history(n: usize) -> (tempfile::TempDir, App) {
    let tmp = make_committed_repo();
    for i in 1..n {
        std::fs::write(tmp.path().join("seed.txt"), format!("change {i}\n")).unwrap();
        assert!(git_succeeds(
            tmp.path(),
            &["commit", "-q", "-am", &format!("change {i}")]
        ));
    }
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    assert!(wait_for_changes(&mut app, |a| a
        .source_control
        .status
        .in_repo));
    app.set_sidebar_view(SidebarView::SourceControl);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !(app.commit_graph.is_loaded() && app.commit_graph.last_row() + 1 == n) {
        app.sync_explorer_panels();
        assert!(std::time::Instant::now() < deadline, "COMMITS loads");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    draw(&mut app, 120, 40);
    (tmp, app)
}

fn press(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    app.handle_key(key(code, mods)).unwrap();
}

/// #871 step 5: Tab/Shift+Tab cycle message box <-> change list <-> COMMITS
/// (hiding the message caret while COMMITS has focus), `r` types in the box
/// and refreshes from the lists, list keys `s`/`u`/`d` stage/unstage/confirm-
/// discard the selected row, and arrows + Enter open the selected change's diff.
#[test]
fn scm_keyboard_tab_stops_refresh_and_list_keys() {
    use crate::git::ChangeKind;
    let (tmp, mut app) = scm_with_two_changes();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !app.commit_graph.is_loaded() {
        app.sync_explorer_panels();
        assert!(std::time::Instant::now() < deadline, "COMMITS loads");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    draw(&mut app, 120, 40);
    let at = |app: &App| match app.source_control.keys {
        KeyStop::Message => "message",
        KeyStop::List => "list",
        KeyStop::Commits => "commits",
        KeyStop::Repositories => "repositories",
        KeyStop::Card => "card",
    };
    assert_eq!(at(&app), "message");
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(at(&app), "list");
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(at(&app), "commits");
    assert!(
        app.commit_graph.selected_working_tree(),
        "the fixed working tree first row is picked"
    );
    draw(&mut app, 120, 40);
    assert_eq!(app.source_control.cursor_screen_pos(true), None);
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(at(&app), "message");
    draw(&mut app, 120, 40);
    assert!(app.source_control.cursor_screen_pos(true).is_some());
    press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(at(&app), "commits");
    press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(at(&app), "list");
    press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(at(&app), "message");

    // `r` types in the message box and refreshes from the list and COMMITS.
    press(&mut app, KeyCode::Char('r'), KeyModifiers::NONE);
    assert_eq!(app.source_control.message, "r");
    app.source_control.message.clear();
    app.source_control.message_cursor = 0;
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    app.status.clear();
    press(&mut app, KeyCode::Char('r'), KeyModifiers::NONE);
    assert_eq!(app.status, "Refreshed Source Control");
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    app.status.clear();
    press(&mut app, KeyCode::Char('r'), KeyModifiers::NONE);
    assert_eq!(app.status, "Refreshed Source Control");
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(at(&app), "message");

    // List keys s/u/d act on the selected row without typing into the message box.
    app.source_control.selected_change = None;
    for code in [KeyCode::Tab, KeyCode::Down, KeyCode::Char('s')] {
        press(&mut app, code, KeyModifiers::NONE);
    }
    assert!(wait_for_changes(&mut app, |a| {
        scm_kind_of(a, "scratch.txt") == Some(ChangeKind::StagedAdded)
    }));
    assert_eq!(scm_kind_of(&app, "seed.txt"), Some(ChangeKind::Modified));
    press(&mut app, KeyCode::Char('u'), KeyModifiers::NONE);
    assert!(wait_for_changes(&mut app, |a| {
        scm_kind_of(a, "scratch.txt") == Some(ChangeKind::Untracked)
    }));
    press(&mut app, KeyCode::Char('d'), KeyModifiers::NONE);
    let pending = app.pending_discard.as_ref().expect("d asks first");
    assert_eq!(pending.rel_path, "scratch.txt");
    assert!(tmp.path().join("scratch.txt").exists());
    assert!(app.source_control.message.is_empty(), "no key was typed");
    app.cancel_pending_discard();

    // Down from the message box steps into the list and Enter opens the diff.
    press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(at(&app), "message");
    app.source_control.selected_change = None;
    for code in [KeyCode::Down, KeyCode::Down, KeyCode::Up, KeyCode::Enter] {
        press(&mut app, code, KeyModifiers::NONE);
    }
    let diff = app.editor.diff.as_ref().expect("Enter opens a diff");
    assert!(
        diff.right_path.ends_with("seed.txt"),
        "{:?}",
        diff.right_path
    );
    assert!(app.focus == Pane::Editor);
}

/// #871 step 5: on a clean repo Tab skips the empty change list straight to
/// COMMITS, arrows/Home/End/PageUp/Enter/Left/Right navigate and toggle it,
/// clicking a commit row gives COMMITS focus there, and clicking the message
/// input returns focus to the box.
#[test]
fn commits_keyboard_navigation_click_focus_and_empty_list_tab() {
    let (_tmp, mut app) = scm_with_history(40);
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::Commits);

    assert!(
        app.commit_graph.selected_working_tree(),
        "the fixed working tree first row is picked"
    );
    let summary = |app: &App| app.commit_graph.selected_commit().unwrap().summary.clone();
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(
        summary(&app),
        "change 39",
        "the newest commit comes right after"
    );
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(summary(&app), "change 38");
    press(&mut app, KeyCode::End, KeyModifiers::NONE);
    assert_eq!(summary(&app), "init");
    let buf = draw_buffer(&mut app, 120, 40);
    let area = app.commit_graph.last_area;
    let drawn: String = (area.y..area.bottom())
        .flat_map(|y| (area.x..area.right()).map(move |x| (x, y)))
        .map(|(x, y)| buf[(x, y)].symbol().to_string())
        .collect();
    assert!(
        drawn.contains("init"),
        "End scrolls oldest commit on screen"
    );
    press(&mut app, KeyCode::PageUp, KeyModifiers::NONE);
    assert_ne!(summary(&app), "init");
    press(&mut app, KeyCode::Home, KeyModifiers::NONE);
    assert!(
        app.commit_graph.selected_working_tree(),
        "Home picks the fixed working tree first row"
    );
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(summary(&app), "change 39");
    let short = app
        .commit_graph
        .selected_commit()
        .unwrap()
        .short_hash
        .clone();
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.status, format!("Loading commit {short}\u{2026}"));
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert!(app.commit_graph.collapsed);
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(
        summary(&app),
        "change 39",
        "collapsed section does not move"
    );
    press(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert!(!app.commit_graph.collapsed);

    // Click a visible commit row to give COMMITS keys there, then click message box.
    draw(&mut app, 120, 40);
    let row_y = (0..40)
        .find(|&y| {
            app.commit_graph
                .commit_at(y)
                .is_some_and(|c| c.summary == "change 37")
        })
        .expect("change 37 is drawn");
    let x = app.commit_graph.last_area.x + 4;
    left_click(&mut app, x, row_y);
    assert_eq!(app.source_control.keys, KeyStop::Commits);
    assert_eq!(summary(&app), "change 37");
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(summary(&app), "change 36");
    draw(&mut app, 120, 40);
    let input = app.source_control.last_input_area;
    left_click(&mut app, input.x + 1, input.y);
    assert_eq!(app.source_control.keys, KeyStop::Message);
}

/// #871 (review of #2733): Tab to COMMITS before its history has loaded
/// picks the newest commit once it lands, so Enter opens it; nothing stayed
/// picked until an arrow was pressed.
#[test]
fn commits_given_the_keys_while_loading_pick_the_newest_once_loaded() {
    let tmp = make_committed_repo();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    assert!(wait_for_changes(&mut app, |a| a
        .source_control
        .status
        .in_repo));
    app.set_sidebar_view(SidebarView::SourceControl);
    assert!(!app.commit_graph.is_loaded(), "COMMITS is still loading");
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::Commits);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !app.commit_graph.is_loaded() {
        app.sync_explorer_panels();
        assert!(std::time::Instant::now() < deadline, "COMMITS loads");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        app.commit_graph.selected_working_tree(),
        "the fixed working tree first row is picked once loaded"
    );
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(
        app.commit_graph
            .selected_commit()
            .map(|c| c.summary.as_str()),
        Some("init")
    );
}

/// #871: a partly staged file has a row in Staged and one in Changes; `s`
/// on the Staged row and `u` on the Changes row leave both halves where
/// they are, as the mouse's row actions do, instead of `git add` or `git
/// reset` on the whole file.
#[test]
fn list_keys_keep_a_partly_staged_files_halves_apart() {
    use crate::git::ChangeSection;
    let tmp = make_committed_repo();
    let git = |args: &[&str]| git_succeeds(tmp.path(), args);
    std::fs::write(tmp.path().join("seed.txt"), b"staged\n").unwrap();
    assert!(git(&["add", "seed.txt"]));
    std::fs::write(tmp.path().join("seed.txt"), b"staged\nunstaged\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    wait_for_changes(&mut app, |a| a.source_control.entries.len() >= 2);
    app.set_sidebar_view(SidebarView::SourceControl);
    app.handle_key(key(KeyCode::Tab, KeyModifiers::NONE))
        .unwrap();
    let row = |app: &App, section| {
        let entries = &app.source_control.entries;
        entries.iter().position(|e| e.kind.section() == section)
    };
    app.source_control.selected_change = row(&app, ChangeSection::Staged);
    app.handle_key(key(KeyCode::Char('s'), KeyModifiers::NONE))
        .unwrap();
    assert!(!git(&["diff", "--quiet"]), "s staged the unstaged half");
    app.source_control.selected_change = row(&app, ChangeSection::Changes);
    app.handle_key(key(KeyCode::Char('u'), KeyModifiers::NONE))
        .unwrap();
    assert!(
        !git(&["diff", "--cached", "--quiet"]),
        "u unstaged the staged half"
    );
}

/// #871: the Commit button's and menus' actions are on the palette, so
/// they need no click: Git: Checkout to… opens the branch picker, Git:
/// Stash asks for a name, and Git: Commit commits the message.
#[test]
fn git_checkout_stash_and_commit_run_from_the_palette() {
    use crate::widgets::command_palette::Command;
    let (tmp, mut app) = scm_ready_to_commit();
    let run = |app: &mut App, id: &str| app.run_command(Command::from_id(id).unwrap());
    run(&mut app, "git_checkout_to");
    assert_eq!(app.branch_purpose, crate::app::BranchPurpose::Checkout);
    assert!(
        app.branch_picker.take().is_some(),
        "the branch picker opens"
    );
    run(&mut app, "git_stash");
    assert!(
        app.input_prompt.take().is_some(),
        "the stash name prompt opens"
    );
    app.source_control.message = String::from("from the palette");
    run(&mut app, "git_commit");
    wait_for_git_net(&mut app);
    assert_eq!(last_commit_subject(tmp.path()), "from the palette");
}

/// #1438: Commit with an unsaved tab refuses empty messages before asking,
/// opens and renders the UNSAVED CHANGES prompt without committing, cancels
/// cleanly on Esc, and commits the on-disk text while keeping the tab dirty
/// on Commit Anyway (`c`).
#[test]
fn unsaved_commit_prompt_refuses_empty_renders_cancels_and_commits_anyway() {
    let (tmp, mut app) = scm_with_unsaved_tab();
    let head = git_stdout_untrimmed(tmp.path(), &["rev-parse", "HEAD"]);

    // Empty message is refused before asking about unsaved tabs.
    app.source_control.message.clear();
    app.source_control.message_cursor = 0;
    app.commit_source_control();
    assert!(app.pending_unsaved_scm.is_none());
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("Empty commit message")
    );

    // Non-empty message opens the prompt and holds the commit.
    app.source_control.message = "bump seed".to_string();
    app.source_control.message_cursor = app.source_control.message.chars().count();
    app.commit_source_control();
    wait_for_git_net(&mut app);
    let pending = app.pending_unsaved_scm.as_ref().expect("the prompt opens");
    assert_eq!(pending.op, ScmWrite::Commit);
    assert_eq!(pending.files, vec![tmp.path().join("seed.txt")]);
    assert_eq!(
        git_stdout_untrimmed(tmp.path(), &["rev-parse", "HEAD"]),
        head,
        "no commit yet"
    );
    let rendered = draw_screen(&mut app, 120, 40);
    assert!(rendered.contains("UNSAVED CHANGES"), "{rendered}");
    assert!(rendered.contains("Save All & Commit"), "{rendered}");
    assert!(rendered.contains("seed.txt"), "{rendered}");

    // Esc closes the prompt with no commit and preserves the message and dirty edit.
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    wait_for_git_net(&mut app);
    assert!(app.pending_unsaved_scm.is_none());
    assert_eq!(
        git_stdout_untrimmed(tmp.path(), &["rev-parse", "HEAD"]),
        head
    );
    assert!(app.editor.dirty);
    assert_eq!(app.source_control.message, "bump seed");

    // Commit Anyway (`c`) commits disk text and leaves the tab unsaved.
    app.commit_source_control();
    press(&mut app, KeyCode::Char('c'), KeyModifiers::NONE);
    wait_for_git_net(&mut app);
    assert!(app.pending_unsaved_scm.is_none());
    assert_eq!(
        git_stdout_untrimmed(tmp.path(), &["show", "HEAD:seed.txt"]),
        "changed\n"
    );
    assert!(app.editor.dirty, "Commit Anyway saves nothing");
}

/// #1438: an unsaved tab outside the repository does not hold the commit, and
/// an open unsaved-commit prompt refuses to commit if Source Control moved to
/// another repository before the choice is made.
#[test]
fn unsaved_commit_prompt_ignores_outside_tabs_and_guards_repo_switch() {
    let (tmp, mut app) = scm_ready_to_commit();
    let elsewhere = tempfile::tempdir().unwrap();
    let other = elsewhere.path().join("scratch.txt");
    std::fs::write(&other, "scratch\n").unwrap();
    app.editor.open_pinned(&other).unwrap();
    app.editor.insert_str("more ");
    assert!(app.editor.dirty);
    app.source_control.message = "bump seed".to_string();
    app.source_control.message_cursor = app.source_control.message.chars().count();
    app.commit_source_control();
    wait_for_git_net(&mut app);
    assert!(app.pending_unsaved_scm.is_none(), "no prompt");
    assert_eq!(
        git_stdout_untrimmed(tmp.path(), &["show", "HEAD:seed.txt"]),
        "changed\n"
    );
    assert_eq!(last_commit_message(tmp.path()), "bump seed\n\n");

    let (tmp, mut app) = scm_with_unsaved_tab();
    let head = git_stdout_untrimmed(tmp.path(), &["rev-parse", "HEAD"]);
    app.commit_source_control();
    let other_repo = tempfile::tempdir().unwrap();
    app.pending_unsaved_scm
        .as_mut()
        .expect("the prompt opens")
        .root = other_repo.path().to_path_buf();
    press(&mut app, KeyCode::Char('c'), KeyModifiers::NONE);
    wait_for_git_net(&mut app);
    assert!(app.pending_unsaved_scm.is_none());
    assert_eq!(
        git_stdout_untrimmed(tmp.path(), &["rev-parse", "HEAD"]),
        head
    );
    assert!(
        app.status.contains("moved to another repository"),
        "{}",
        app.status
    );
}

fn stash_names(root: &std::path::Path) -> String {
    git_stdout_untrimmed(root, &["stash", "list", "--format=%gs"])
}

/// #1581: Stash prompts for a name (Esc cancels, blank yields git's `WIP on`,
/// non-empty commit box seeds the first line, and Stash Include Untracked
/// takes untracked files with a typed name).
#[test]
fn stash_create_prompts_seeded_name_untracked_blank_wip_and_esc() {
    let (tmp, mut app) = scm_ready_to_commit();
    app.source_control.message.clear();
    app.stash_source_control();
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.input_prompt.is_none(), "Esc closes the prompt");
    assert_eq!(stash_names(tmp.path()), "", "Esc stashes nothing");
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("seed.txt")).unwrap(),
        "changed\n"
    );

    // Blank submission creates a default `WIP on` stash.
    app.stash_source_control();
    app.submit_input_prompt();
    let names = stash_names(tmp.path());
    assert!(names.starts_with("WIP on main: "), "{names}");

    // Seeded from commit box first line.
    std::fs::write(tmp.path().join("seed.txt"), b"changed again\n").unwrap();
    app.source_control.message = "retry tweak\n\nlonger body".to_string();
    app.stash_source_control();
    let prompt = app.input_prompt.as_ref().expect("the name prompt opens");
    assert_eq!(
        prompt.purpose,
        crate::widgets::input_prompt::InputPurpose::StashMessage {
            kind: crate::git::StashKind::Tracked
        }
    );
    assert_eq!(prompt.value, "retry tweak");
    app.submit_input_prompt();
    assert!(app.input_prompt.is_none());
    assert!(
        stash_names(tmp.path()).starts_with("On main: retry tweak\n"),
        "{}",
        stash_names(tmp.path())
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("seed.txt")).unwrap(),
        "seed\n"
    );

    // Include Untracked asks too, and takes a typed name.
    std::fs::write(tmp.path().join("new.txt"), b"fresh\n").unwrap();
    app.source_control.message.clear();
    app.stash_include_untracked_source_control();
    assert_eq!(
        app.input_prompt
            .as_ref()
            .expect("the -u prompt opens")
            .value,
        "",
        "an empty commit box seeds nothing"
    );
    append_and_submit_prompt(&mut app, "spike");
    assert!(
        stash_names(tmp.path()).starts_with("On main: spike\nOn main: retry tweak\n"),
        "{}",
        stash_names(tmp.path())
    );
    assert!(!tmp.path().join("new.txt").exists(), "-u took the new file");
}

/// #1581: View Stash says when there are no stashes, otherwise lists each
/// stash with age and files and opens its patch without applying or dropping.
#[test]
fn view_stash_lists_files_opens_patch_and_handles_empty() {
    use crate::widgets::command_palette::Command;
    let (tmp, mut app) = scm_ready_to_commit();
    app.run_command(Command::GitViewStash);
    assert!(app.list_picker.is_none());
    assert_eq!(app.status, "No stashes to choose");
    assert!(app.git_view_job.is_none());

    std::fs::write(tmp.path().join("seed.txt"), b"retries = 5\n").unwrap();
    git_ok(tmp.path(), &["stash", "push", "-m", "retries"]);
    std::fs::write(tmp.path().join("other.txt"), b"x\n").unwrap();
    git_ok(tmp.path(), &["stash", "push", "-u", "-m", "other"]);
    app.run_command(Command::GitViewStash);
    let picker = app.list_picker.as_ref().expect("the picker opens");
    assert_eq!(picker.title, "View Stash");
    let labels: Vec<&str> = picker.rows.iter().map(|r| r.label.as_str()).collect();
    assert!(
        labels[0].starts_with("stash@{0}: On main: other \u{b7} ")
            && labels[0].ends_with(" \u{b7} other.txt"),
        "{labels:?}"
    );
    assert!(labels[1].ends_with(" \u{b7} seed.txt"), "{labels:?}");
    app.list_picker.as_mut().unwrap().select_next();
    app.confirm_list_picker();
    crate::test_budget::await_spawned(
        std::time::Duration::from_secs(10),
        "the stash patch",
        || {
            app.drain_git_view();
            app.git_view_job.is_none()
        },
    );
    assert_eq!(app.status, "Opened stash@{1}");
    assert_eq!(app.editor.path.as_deref(), Some(Path::new("stash@{1}")));
    let body = app.editor.lines.join("\n");
    assert!(body.contains("+retries = 5"), "{body}");
    assert_eq!(
        stash_names(tmp.path()).lines().count(),
        2,
        "nothing dropped"
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("seed.txt")).unwrap(),
        "seed\n",
        "nothing applied"
    );
}

/// #1128 fixture: a repository with two stashes, `stash@{0}: quick
/// experiment` and `stash@{1}: WIP payment retries`, and the Drop Stash
/// picker open on the second.
fn drop_stash_picker_1128() -> (tempfile::TempDir, App) {
    let tmp = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| git_ok(tmp.path(), args);
    git_init(tmp.path());
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "t"]);
    std::fs::write(tmp.path().join("billing.py"), "v1\n").unwrap();
    git(&["add", "billing.py"]);
    git(&["commit", "-qm", "billing"]);
    std::fs::write(tmp.path().join("billing.py"), "half-finished refactor\n").unwrap();
    git(&["stash", "push", "-q", "-m", "WIP payment retries"]);
    std::fs::write(tmp.path().join("billing.py"), "v2\n").unwrap();
    git(&["stash", "push", "-q", "-m", "quick experiment"]);
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.open_stash_picker(crate::widgets::list_picker::ListPurpose::StashDrop);
    app.list_picker.as_mut().unwrap().select_next();
    (tmp, app)
}

fn stash_messages_1128(root: &Path) -> Vec<String> {
    crate::git::list_stashes(root)
        .unwrap()
        .into_iter()
        .map(|s| s.message)
        .collect()
}

/// #1128: Drop Stash asks before deleting (ignoring Enter and modified
/// Ctrl+Shift+Y), cancels on N or Esc keeping all stashes, and drops on
/// Shift+Y.
#[test]
fn drop_stash_confirms_ignores_enter_and_modified_y_and_cancels_on_n_or_esc() {
    let (tmp, mut app) = drop_stash_picker_1128();
    app.confirm_list_picker();
    assert_eq!(stash_messages_1128(tmp.path()).len(), 2);
    let screen = draw_screen(&mut app, 160, 40);
    assert!(screen.contains("DROP STASH?"), "{screen}");
    assert!(screen.contains("WIP payment retries"), "{screen}");

    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(stash_messages_1128(tmp.path()).len(), 2, "Enter keeps it");
    press(
        &mut app,
        KeyCode::Char('Y'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(
        stash_messages_1128(tmp.path()).len(),
        2,
        "Ctrl+Shift+Y kept it"
    );
    assert!(draw_screen(&mut app, 160, 40).contains("DROP STASH?"));

    // N and Esc both cancel and keep every stash.
    for answer in [KeyCode::Char('n'), KeyCode::Esc] {
        press(&mut app, answer, KeyModifiers::NONE);
        assert_eq!(stash_messages_1128(tmp.path()).len(), 2, "{answer:?}");
        assert_eq!(app.status, "Kept the stash");
        assert!(!draw_screen(&mut app, 160, 40).contains("DROP STASH?"));
        app.open_stash_picker(crate::widgets::list_picker::ListPurpose::StashDrop);
        app.list_picker.as_mut().unwrap().select_next();
        app.confirm_list_picker();
    }

    press(&mut app, KeyCode::Char('Y'), KeyModifiers::SHIFT);
    let left = stash_messages_1128(tmp.path());
    assert_eq!(left.len(), 1, "Shift+Y answers: {left:?}");
    assert!(left[0].contains("quick experiment"), "{left:?}");
    assert!(app.status.starts_with("Dropped stash"), "{}", app.status);
    assert!(!draw_screen(&mut app, 160, 40).contains("DROP STASH?"));
}

/// #1128: Drop Stash still drops the originally named stash if another stash
/// is pushed while the prompt is open, and refuses cleanly if the named stash
/// was already dropped elsewhere.
#[test]
fn drop_stash_tracks_named_stash_when_list_shifts_or_disappears() {
    let (tmp, mut app) = drop_stash_picker_1128();
    app.confirm_list_picker();
    std::fs::write(tmp.path().join("billing.py"), "v3\n").unwrap();
    git_ok(
        tmp.path(),
        &["stash", "push", "-q", "-m", "pushed meanwhile"],
    );
    press(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    let left = stash_messages_1128(tmp.path());
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(
        left.iter().all(|m| !m.contains("WIP payment retries")),
        "the named stash went: {left:?}"
    );
    assert!(
        left.iter().any(|m| m.contains("quick experiment")),
        "the one now at its old index stayed: {left:?}"
    );
    assert!(app.status.starts_with("Dropped stash"), "{}", app.status);

    // Arm on `quick experiment` (now stash@{1}), drop it externally, then answer y.
    app.open_stash_picker(crate::widgets::list_picker::ListPurpose::StashDrop);
    app.list_picker.as_mut().unwrap().select_next();
    app.confirm_list_picker();
    git_ok(tmp.path(), &["stash", "drop", "-q", "stash@{1}"]);
    press(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    let left = stash_messages_1128(tmp.path());
    assert_eq!(left.len(), 1, "nothing else dropped: {left:?}");
    assert!(left[0].contains("pushed meanwhile"), "{left:?}");
    assert!(
        app.status.contains("no longer in the stash list"),
        "{}",
        app.status
    );
}

/// #1334: focused commit box exposes a visible caret that tracks typed chars,
/// Home/End and Ctrl+Home/Ctrl+End navigate line vs whole message, Enter /
/// Shift+Enter / Alt+Enter insert newlines without committing, pasted
/// multi-line bodies stay intact, Cmd/Ctrl+Enter never commit, and only a
/// mouse click on Commit submits the message.
#[test]
fn commit_box_editing_multiline_home_end_caret_and_mouse_only_commit() {
    let (tmp, mut app) = scm_ready_to_commit();
    assert!(app.source_control.status.in_repo);

    // Visible caret tracks typed characters inside the rendered input box.
    draw(&mut app, 80, 30);
    for c in "fix".chars() {
        app.handle_source_control_key(key(KeyCode::Char(c), KeyModifiers::NONE));
    }
    draw(&mut app, 80, 30);
    assert!(app.cursor_should_be_visible());
    let (cx, cy) = app
        .source_control
        .cursor_screen_pos(true)
        .expect("focused SC panel exposes a caret cell");
    let r = app.source_control.last_input_area;
    assert!(cx >= r.x + 2 && cx < r.x + r.width - 1 && cy == r.y + 1);
    assert_eq!(cx, r.x + 2 + 3);
    app.source_control.message.clear();
    app.source_control.message_cursor = 0;

    // Home/End work on the caret's line; Ctrl+Home/Ctrl+End on the whole message.
    app.handle_paste("Add rounding\n\nRounds to cents.\nFixes 42");
    let sc_key = |app: &mut App, code: KeyCode, mods: KeyModifiers| {
        app.handle_source_control_key(key(code, mods));
    };
    sc_key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    sc_key(&mut app, KeyCode::Home, KeyModifiers::NONE);
    sc_key(&mut app, KeyCode::Char('['), KeyModifiers::NONE);
    sc_key(&mut app, KeyCode::End, KeyModifiers::NONE);
    sc_key(&mut app, KeyCode::Char(']'), KeyModifiers::NONE);
    assert_eq!(
        app.source_control.message,
        "Add rounding\n\n[Rounds to cents.]\nFixes 42"
    );
    sc_key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
    sc_key(&mut app, KeyCode::Char('>'), KeyModifiers::NONE);
    sc_key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
    sc_key(&mut app, KeyCode::Char('.'), KeyModifiers::NONE);
    assert_eq!(
        app.source_control.message,
        ">Add rounding\n\n[Rounds to cents.]\nFixes 42."
    );
    app.source_control.message.clear();
    app.source_control.message_cursor = 0;

    // 普通 Enter、Shift+Enter、Alt+Enter 都只插入换行，不提交。
    for (idx, modifier) in [
        KeyModifiers::NONE,
        KeyModifiers::SHIFT,
        KeyModifiers::ALT,
    ]
    .into_iter()
    .enumerate()
    {
        app.source_control.clear_message();
        std::fs::write(tmp.path().join("seed.txt"), format!("step {idx}\n")).unwrap();
        let prev = last_commit_message(tmp.path());
        let subj = format!("subj {idx}");
        for c in subj.chars() {
            sc_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
        }
        sc_key(&mut app, KeyCode::Enter, modifier);
        sc_key(&mut app, KeyCode::Enter, modifier);
        for c in "body".chars() {
            sc_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
        }
        assert_eq!(
            app.source_control.message,
            format!("{subj}\n\nbody"),
            "{modifier:?}"
        );
        assert_eq!(
            last_commit_message(tmp.path()),
            prev,
            "{modifier:?} + Enter must not commit"
        );
        assert!(
            app.git_net_job.is_none(),
            "{modifier:?} + Enter must not start a commit"
        );
    }

    // Ctrl+Enter / Cmd+Enter 不再提交，也不改变消息草稿。
    for modifier in [KeyModifiers::CONTROL, KeyModifiers::SUPER] {
        app.source_control.clear_message();
        app.source_control.insert_str("no shortcut commit");
        let prev = last_commit_message(tmp.path());
        sc_key(&mut app, KeyCode::Enter, modifier);
        assert_eq!(
            app.source_control.message, "no shortcut commit",
            "{modifier:?} must not edit or clear the draft"
        );
        assert_eq!(
            last_commit_message(tmp.path()),
            prev,
            "{modifier:?} must not commit"
        );
        assert!(
            app.git_net_job.is_none(),
            "{modifier:?} must not start a commit"
        );
    }

    // Pasted multi-line CRLF message is committed intact by clicking Commit.
    app.source_control.clear_message();
    std::fs::write(tmp.path().join("seed.txt"), b"pasted\n").unwrap();
    app.handle_paste("Fix rounding\r\n\r\nTotals were floats\r\nFixes #42");
    draw(&mut app, 120, 40);
    let button = app.source_control.last_button_area;
    assert!(
        button.width > 0 && button.height > 0,
        "the Commit button is drawn"
    );
    click_and_release(&mut app, button.x + 1, button.y);
    wait_for_git_net(&mut app);
    assert_eq!(
        last_commit_message(tmp.path()),
        "Fix rounding\n\nTotals were floats\nFixes #42\n\n"
    );
    assert_eq!(app.source_control.message, "", "提交后清空提交框");

    // Plain Enter only adds a newline; a one-line message commits on click.
    app.source_control.clear_message();
    std::fs::write(tmp.path().join("seed.txt"), b"one-line\n").unwrap();
    for c in "one line".chars() {
        sc_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    sc_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.source_control.message, "one line\n", "Enter only wraps");
    draw(&mut app, 120, 40);
    let button = app.source_control.last_button_area;
    click_and_release(&mut app, button.x + 1, button.y);
    wait_for_git_net(&mut app);
    assert_eq!(last_commit_message(tmp.path()), "one line\n\n");
    assert_eq!(app.source_control.message, "");
}

/// #1336: finishing a conflicted `git revert` from Source Control commits
/// git's whole message, "This reverts commit <sha>." included, as
/// `git revert --continue` would.
#[test]
fn finishing_a_conflicted_revert_commits_gits_whole_message() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let git = |args: &[&str]| git_succeeds(root, args);
    std::fs::write(root.join("seed.txt"), b"rate = 2\n").unwrap();
    git(&["commit", "-qam", "Raise rate", "-m", "Body explaining why."]);
    let reverted = git_stdout(root, &["rev-parse", "HEAD"]);
    std::fs::write(root.join("seed.txt"), b"rate = 3\n").unwrap();
    git(&["commit", "-qam", "Raise rate again"]);
    assert!(
        !git(&["revert", "--no-edit", "HEAD~1"]),
        "staging: the revert stops on a conflict"
    );
    std::fs::write(root.join("seed.txt"), b"rate = 1\n").unwrap();
    git(&["add", "seed.txt"]);
    let mut app = App::new(root.to_path_buf()).unwrap();
    wait_for_changes(&mut app, |a| !a.source_control.message.is_empty());
    app.set_sidebar_view(SidebarView::SourceControl);
    let expected = format!("Revert \"Raise rate\"\n\nThis reverts commit {reverted}.");
    assert_eq!(app.source_control.message, expected);
    app.commit_source_control();
    wait_for_git_net(&mut app);
    assert_eq!(last_commit_message(root), format!("{expected}\n\n"));
}

/// #858: refused commits report the reason on one line as an error, clean
/// commits report git's first line while logging the diffstat; Enter /
/// Ctrl+Enter never commit or push (commits are mouse-only via the Commit
/// button), while the explicit Commit & Push action still commits and pushes.
#[test]
fn enter_shortcuts_do_not_commit_and_commit_feedback_is_one_line() {
    let (tmp, remote) = repo_with_bare_origin();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);

    // Refused commit (nothing to commit) names the reason on one line.
    app.source_control.message = "fix: nothing here".to_string();
    app.source_control.message_cursor = app.source_control.message.chars().count();
    app.commit_source_control();
    wait_for_git_net(&mut app);
    assert!(app.source_control.commit_feedback_is_error);
    let feedback = app
        .source_control
        .commit_feedback
        .clone()
        .unwrap_or_default();
    let shown = crate::git::headline(&feedback);
    assert!(shown.contains("nothing to commit"), "{shown:?}");
    assert!(!app.status.contains('\n'), "{:?}", app.status);
    assert!(app.status.contains("nothing to commit"), "{:?}", app.status);

    // Enter wraps and Ctrl+Enter does nothing; neither commits nor pushes.
    std::fs::write(tmp.path().join("seed.txt"), b"changed\n").unwrap();
    app.source_control.message = "fix: one line".to_string();
    app.source_control.message_cursor = app.source_control.message.chars().count();
    let head_before = git_stdout_untrimmed(tmp.path(), &["rev-parse", "HEAD"]);
    app.handle_source_control_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.source_control.message, "fix: one line\n");
    assert!(app.git_net_job.is_none(), "Enter must not start a commit");
    app.handle_source_control_key(key(KeyCode::Enter, KeyModifiers::CONTROL));
    assert_eq!(app.source_control.message, "fix: one line\n");
    assert!(
        app.git_net_job.is_none(),
        "Ctrl+Enter must not start a commit"
    );
    assert_eq!(
        git_stdout_untrimmed(tmp.path(), &["rev-parse", "HEAD"]),
        head_before,
        "Neither Enter nor Ctrl+Enter may commit"
    );

    // A mouse click on Commit reports git's first line and logs the diffstat.
    assert!(
        wait_for_changes(&mut app, |a| {
            a.source_control
                .entries
                .iter()
                .any(|e| e.path == "seed.txt")
        }),
        "Source Control should load the changed file before drawing"
    );
    draw(&mut app, 120, 40);
    let button = app.source_control.last_button_area;
    assert!(
        button.width > 0 && button.height > 0,
        "the Commit button is drawn"
    );
    click_and_release(&mut app, button.x + 1, button.y);
    wait_for_git_net(&mut app);
    let feedback = app
        .source_control
        .commit_feedback
        .clone()
        .unwrap_or_default();
    assert!(
        feedback.starts_with("[main ") && feedback.ends_with("] fix: one line"),
        "{feedback:?}"
    );
    assert_eq!(app.status, format!("Committed: {feedback}"));
    let logged = app.git_output_log.last().cloned().unwrap_or_default();
    assert!(logged.contains("1 file changed"), "{logged:?}");

    // The explicit Commit & Push action still commits and pushes to origin.
    std::fs::write(tmp.path().join("seed.txt"), b"changed twice\n").unwrap();
    app.source_control.message = "fix: bump seed".to_string();
    app.source_control.message_cursor = app.source_control.message.chars().count();
    app.commit_and_push_source_control();
    wait_for_git_net(&mut app);
    let log_out = git_stdout_untrimmed(remote.path(), &["log", "--oneline"]);
    assert!(
        log_out.lines().count() >= 3 && log_out.contains("fix: bump seed"),
        "Commit & Push must commit and push: {log_out:?}"
    );
}

#[test]
fn saving_records_a_local_history_snapshot_that_diffs_and_restores() {
    let tmp = tempfile::tempdir().unwrap();
    let hist = tempfile::tempdir().unwrap();
    let f = tmp.path().join("note.txt");
    std::fs::write(&f, "v1\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.history_root = hist.path().to_path_buf();
    app.editor.open(&f).unwrap();
    app.focus_pane(Pane::Editor);

    // Type and save: the save hook records a snapshot of the on-disk bytes
    // (off-thread, so poll for it).
    app.handle_key(key(KeyCode::Char('X'), KeyModifiers::NONE))
        .unwrap();
    app.save();
    let saved = std::fs::read_to_string(&f).unwrap();
    let snaps = wait_for_snapshots(&app.history_root, &f);
    assert_eq!(snaps.len(), 1, "a save must record one snapshot");
    assert_eq!(
        std::fs::read_to_string(&snaps[0].file).unwrap(),
        saved,
        "the snapshot holds exactly what hit the disk"
    );

    // Clicking the snapshot row opens a diff of snapshot vs working file and
    // arms restore.
    let hash = format!("local:{}", snaps[0].millis);
    app.open_timeline_diff(f.clone(), hash);
    assert!(
        app.editor.diff.is_some(),
        "a local snapshot row opens a diff view"
    );
    assert!(app.history_restore.is_some(), "restore is armed");

    // Corrupt the file, then restore the snapshot back over it.
    std::fs::write(&f, "clobbered\n").unwrap();
    app.restore_history_snapshot();
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        saved,
        "restore writes the snapshot contents back to disk"
    );
}

/// Restoring a snapshot preserves any overwritten version (even a recent
/// snapshot inside the merge window or an unsnapshotted external write), and
/// a failed snapshot click disarms any previously armed restore.
#[test]
fn snapshot_restore_preserves_overwritten_versions_and_disarms_on_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let hist = tempfile::tempdir().unwrap();
    let f = tmp.path().join("a.rs");
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.history_root = hist.path().to_path_buf();
    let now = super::now_millis();
    crate::history::record_in(&app.history_root, &f, b"v1\n", now - 60_000).unwrap();
    crate::history::record_in(&app.history_root, &f, b"v2\n", now - 1_000).unwrap();
    std::fs::write(&f, "v3 by an agent\n").unwrap();
    app.history_restore = Some((f.clone(), now - 60_000, b"v1\n".to_vec()));
    app.restore_history_snapshot();
    assert_eq!(std::fs::read(&f).unwrap(), b"v1\n");
    let held: Vec<Vec<u8>> = crate::history::entries_in(&app.history_root, &f)
        .iter()
        .map(|s| std::fs::read(&s.file).unwrap())
        .collect();
    assert!(held.contains(&b"v2\n".to_vec()), "{held:?}");
    assert!(held.contains(&b"v3 by an agent\n".to_vec()), "{held:?}");

    // A failed click on a pruned snapshot disarms any previously armed restore.
    let a = tmp.path().join("a.txt");
    let b = tmp.path().join("b.txt");
    std::fs::write(&a, "a-disk\n").unwrap();
    std::fs::write(&b, "b-disk\n").unwrap();
    crate::history::record_in(&app.history_root, &a, b"a-old\n", 1000).unwrap();
    app.editor.open(&a).unwrap();
    app.open_timeline_diff(a.clone(), "local:1000".into());
    assert!(app.history_restore.is_some());
    app.open_timeline_diff(b, "local:999".into());
    assert_eq!(app.status, "Snapshot no longer available");
    assert!(app.history_restore.is_none());
    app.restore_history_snapshot();
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "a-disk\n",
        "stale restore must not clobber a.txt"
    );
}

/// #349 review: restoring a snapshot with provenance seats carries those seats
/// onto the reverted buffer and its newly recorded snapshot (without losing the
/// overwritten version inside the merge window), whereas restoring a snapshot
/// without a sidecar clears provenance so every line returns to unknown.
#[test]
fn restoring_a_snapshot_carries_or_clears_provenance_seats() {
    use crate::provenance::Seat;
    let tmp = tempfile::tempdir().unwrap();
    let hist = tempfile::tempdir().unwrap();
    let f = tmp.path().join("note.txt");
    let (v1, v2) = (b"one\ntwo\n".as_slice(), b"one\ntwo\nthree\n".as_slice());
    let mut seats_v1 = crate::provenance::Provenance::new();
    seats_v1.record(0..1, Seat::Navigator);
    let mut seats_v2 = crate::provenance::Provenance::new();
    seats_v2.record(2..3, Seat::Agent(String::from("pane 2")));
    let recent = now_millis() - 100;
    crate::history::record_with_seats_in(hist.path(), &f, v1, 1_000, &seats_v1).unwrap();
    crate::history::record_with_seats_in(hist.path(), &f, v2, recent, &seats_v2).unwrap();
    std::fs::write(&f, v2).unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.history_root = hist.path().to_path_buf();
    app.editor.open(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.sync_provenance();
    assert_eq!(app.editor.provenance, seats_v2);

    app.open_timeline_diff(f.clone(), String::from("local:1000"));
    assert!(app.history_restore.is_some());
    // Its seats are the ones it had when shown, whatever is there by now.
    let shown = crate::history::snapshot_file_in(hist.path(), &f, 1_000).unwrap();
    std::fs::remove_file(shown.with_extension("seats")).unwrap();
    app.editor.open(&f).unwrap();
    app.restore_history_snapshot();
    assert_eq!(std::fs::read(&f).unwrap(), v1);
    assert_eq!(app.editor.provenance, seats_v1);

    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "the restore's snapshot",
        || {
            crate::history::entries_in(hist.path(), &f)
                .first()
                .is_some_and(|newest| newest.millis > recent)
        },
    );
    let snaps = crate::history::entries_in(hist.path(), &f);
    assert_eq!(
        snaps.len(),
        3,
        "v1 restored, v2 kept, v1 original: {snaps:?}"
    );
    assert_eq!(std::fs::read(&snaps[0].file).unwrap(), v1);
    assert_eq!(std::fs::read(&snaps[1].file).unwrap(), v2);
    wait_for_seats(hist.path(), &f, snaps[0].millis);
    assert_eq!(
        crate::history::seats_for(hist.path(), &f, snaps[0].millis),
        Some(seats_v1.clone())
    );
    let mut again = App::new(tmp.path().to_path_buf()).unwrap();
    again.history_root = hist.path().to_path_buf();
    again.editor.open(&f).unwrap();
    again.sync_provenance();
    assert_eq!(again.editor.provenance, seats_v1);

    // A snapshot recorded without seats clears provenance back to unknown.
    let g = tmp.path().join("plain.txt");
    let mut seats_g2 = crate::provenance::Provenance::new();
    seats_g2.record(1..2, Seat::Navigator);
    crate::history::record_in(hist.path(), &g, b"one\n", 1_000).unwrap();
    crate::history::record_with_seats_in(
        hist.path(),
        &g,
        b"one\ntwo\n",
        now_millis() - 100,
        &seats_g2,
    )
    .unwrap();
    std::fs::write(&g, b"one\ntwo\n").unwrap();
    app.editor.open(&g).unwrap();
    app.sync_provenance();
    assert_eq!(app.editor.provenance, seats_g2);
    app.open_timeline_diff(g.clone(), String::from("local:1000"));
    app.editor.open(&g).unwrap();
    app.restore_history_snapshot();
    assert_eq!(std::fs::read(&g).unwrap(), b"one\n");
    assert_eq!(
        app.editor.provenance.attributed(),
        0,
        "a snapshot without seats restores every line unknown: {:?}",
        app.editor.provenance
    );
}

/// #1973: the default branch the commit menu names is resolved off the UI
/// thread. The drain that learns the folder is a repository only asks; the
/// name is filed by a later drain, once the resolver's `git` runs answer.
#[test]
fn the_default_branch_is_resolved_off_the_ui_thread() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().canonicalize().unwrap();
    let git = |args: &[&str]| git_ok(&p, args);
    git(&["init", "-q", "-b", "trunk"]);
    git(&["config", "user.email", "a@b"]);
    git(&["config", "user.name", "a"]);
    std::fs::write(p.join("app.py"), "x = 1\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "init"]);
    let mut app = App::new(p.clone()).unwrap();
    let mut asked = false;
    crate::test_budget::await_spawned(
        std::time::Duration::from_secs(2),
        "the git status that asks for the default branch",
        || {
            app.drain_git_responses();
            asked = app.default_branch_ask.is_some();
            asked || app.default_branch_label.is_some()
        },
    );
    assert!(asked, "the default branch was resolved on the UI thread");
    assert!(app.default_branch_label.is_none());
    crate::test_budget::await_spawned(
        std::time::Duration::from_secs(2),
        "the default branch to be filed",
        || {
            app.drain_git_responses();
            app.default_branch_label.is_some()
        },
    );
    assert_eq!(app.default_branch_label.as_deref(), Some("trunk"));
}

/// #1444: View Changes vs main on a branch behind a moved main shows the
/// branch's own work and names the merge base it starts from.
#[test]
fn view_changes_vs_default_branch_starts_from_the_merge_base() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().canonicalize().unwrap();
    let git = |args: &[&str]| git_ok(&p, args);
    git_init_with_identity(&p);
    std::fs::write(p.join("app.py"), "def a():\n    return 1\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "init"]);
    let base = git(&["rev-parse", "--short=7", "HEAD"]);
    git(&["checkout", "-qb", "feature"]);
    std::fs::write(p.join("feature.py"), "def feature():\n    return 2\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "add feature"]);
    git(&["checkout", "-q", "main"]);
    std::fs::write(p.join("teammate.py"), "def teammate():\n    return 3\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "teammate work"]);
    git(&["checkout", "-q", "feature"]);
    let mut app = App::new(p.clone()).unwrap();
    app.view_default_branch_diff_source_control();
    assert_eq!(app.status, "Showing changes since this branch left main");
    assert_eq!(
        app.editor.path.as_deref(),
        Some(std::path::Path::new(&format!(
            "git diff {base} (merge base with main)"
        )))
    );
    let diff = app.editor.diff.as_ref().expect("a diff tab opened");
    let text = format!("{:?}", diff);
    assert!(
        text.contains("feature"),
        "the branch's own file is in the view"
    );
    assert!(
        !text.contains("teammate"),
        "main's later work is not: {text}"
    );
}

#[test]
fn repositories_overview_lists_every_folder_and_a_pin_overrides_the_follow() {
    // #161: with several folders open, the panel shows a REPOSITORIES
    // overview and a clicked row pins the panel until focus crosses
    // folders again.
    let tmp = tempfile::tempdir().unwrap();
    let mk_repo = |name: &str, branch: &str| {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        for args in [
            vec!["init", "-q", "-b", branch],
            vec!["config", "user.email", "a@b"],
            vec!["config", "user.name", "a"],
        ] {
            git_ok(&dir, &args);
        }
        std::fs::write(dir.join("f.txt"), "x\n").unwrap();
        dir
    };
    let a = mk_repo("repa", "main");
    let b = mk_repo("repb", "trunk");

    let mut app = App::new(a.clone()).unwrap();
    app.add_workspace_folder(b.clone());
    let b_canon = b.canonicalize().unwrap();

    // Both workers report their repos; the per-frame sync builds the rows.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let _ = app.drain_git_responses();
        app.sync_focus_flags();
        let rows = &app.source_control.repositories;
        if rows.len() == 2
            && rows.iter().any(|r| r.branch.as_deref() == Some("main"))
            && rows.iter().any(|r| r.branch.as_deref() == Some("trunk"))
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "overview rows never filled: {:?}",
            rows
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        app.source_control
            .repositories
            .iter()
            .all(|r| r.changes >= 1),
        "EVERY repository's untracked file shows in its change count: {:?}",
        app.source_control.repositories
    );

    // Anchor the focus in folder A first, then pin B: the pin wins for
    // as long as the focus stays inside A (further A files included).
    //
    // Compare against the root in the form the workspace holds it, not a
    // canonicalised one: `App::new` stores the primary root verbatim, and
    // on macOS a tempdir arrives as `/var/…` for a `/private/var/…`
    // directory. The app is self-consistent — the follow root derives from
    // the same workspace roots — so canonicalising only this side compares
    // two spellings of one path and fails everywhere `/var` is a symlink.
    let a_root = app
        .roots
        .iter()
        .find(|r| r.ends_with("repa"))
        .expect("folder A is in the workspace")
        .to_path_buf();
    app.editor.open_pinned(&a.join("f.txt")).unwrap();
    let _ = app.drain_git_responses();
    assert_eq!(app.active_scm_root, a_root);
    app.scm_pin = Some(b_canon.clone());
    let _ = app.drain_git_responses();
    assert_eq!(
        app.active_scm_root, b_canon,
        "the pin wins while focus stays put"
    );

    // CROSSING folders with the focus releases the pin: land in B (the
    // follow now agrees with the pinned repo), then back to A — the
    // panel follows again.
    app.editor.open_pinned(&b_canon.join("f.txt")).unwrap();
    let _ = app.drain_git_responses();
    assert!(
        app.scm_pin.is_none(),
        "the cross-folder focus released the pin"
    );
    app.editor.open_pinned(&a.join("f.txt")).unwrap();
    let _ = app.drain_git_responses();
    assert_eq!(
        app.active_scm_root, a_root,
        "after release the panel follows the focus again"
    );
}

#[test]
fn clicking_a_commit_graph_row_shows_commit_detail_without_patch_tab() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), "one\n").unwrap();
    let git = |args: &[&str]| git_succeeds(tmp.path(), args);
    git_init(tmp.path());
    git(&["add", "-A"]);
    git(&["commit", "-qm", "first commit"]);
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    // The arming step of #103: render the DEFAULT Explorer sidebar once so
    // its bottom sections (OPEN EDITORS / TIMELINE / DEPENDENCIES) record
    // their hit rects — real sessions always do this before the user ever
    // reaches Source Control. Stale copies of those rects must not shadow
    // the COMMITS strip that paints in the same rows afterwards.
    {
        let backend = ratatui::backend::TestBackend::new(140, 44);
        let mut term = ratatui::Terminal::new(backend).unwrap();
        term.draw(|f| app.render(f)).unwrap();
    }
    app.set_sidebar_view(SidebarView::SourceControl);
    // Let the git worker deliver status + graph, then render so every
    // sidebar rect (including the COMMITS strip) records its hit area.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut graph_rect = Rect::default();
    let mut row = 0u16;
    let mut ready = false;
    while std::time::Instant::now() < deadline {
        let _ = app.drain_git_responses();
        let _ = app.sync_explorer_panels();
        let backend = ratatui::backend::TestBackend::new(140, 44);
        let mut term = ratatui::Terminal::new(backend).unwrap();
        term.draw(|f| app.render(f)).unwrap();
        graph_rect = app.commit_graph.last_area;
        // Border row、section header、固定 working tree 行之后才是第一个 commit 行。
        row = (graph_rect.y..graph_rect.bottom())
            .find(|&y| app.commit_graph.commit_at(y).is_some())
            .unwrap_or(0);
        if graph_rect.height > 1 && app.commit_graph.commit_at(row).is_some() {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        ready,
        "precondition: the COMMITS graph must render with a clickable row; rect {graph_rect:?}, \
         inflight {:?}, probes {:?}",
        app.graph_fetch.is_some(),
        (40u16..44)
            .map(|y| app.commit_graph.commit_at(y).map(|c| c.short_hash.clone()))
            .collect::<Vec<_>>()
    );
    let col = graph_rect.x + 6;
    let short = app
        .commit_graph
        .commit_at(row)
        .map(|c| c.short_hash.clone())
        .expect("precondition established a commit at the click row");
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), col, row));
    // The patch is read off the UI thread.
    crate::test_budget::await_spawned(
        std::time::Duration::from_secs(10),
        "the commit detail",
        || {
            app.drain_git_view();
            app.git_view_job.is_none()
        },
    );
    assert!(
        app.status.contains("Showing commit"),
        "clicking a commit row must show its detail; status: {:?}",
        app.status
    );
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("clicking a commit row enters the history detail");
    assert_eq!(detail.mode.short_label(), short);
    assert_eq!(detail.messages.len(), 1);
    assert_eq!(detail.messages[0].text, "first commit");
    let meta = detail
        .meta
        .as_ref()
        .expect("单 commit 详情加载提交人与提交时间");
    assert_eq!(meta.author, "a");
    assert!(meta.timestamp > 0, "详情时间戳应来自 git 提交时间");
    assert!(detail.entries.iter().any(|e| e.path == "a.txt"));
    let old_patch_label = format!("commit {short}");
    assert!(
        app.editor
            .iter_tabs()
            .all(|e| e.path.as_deref() != Some(Path::new(&old_patch_label))),
        "clicking a commit row must not open the old commit patch tab"
    );
}

/// The issue's repo (#1556), open on `f.py` with its blame in: line 2 was
/// raised to `b = 20` by a commit whose message has a body, and line 3,
/// `c = 3`, is not committed. The caret is on line 2.
fn blamed_line_app() -> (tempfile::TempDir, App) {
    let tmp = make_committed_repo();
    let p = tmp.path();
    std::fs::write(p.join("f.py"), "a = 1\nb = 2\n").unwrap();
    assert!(git_succeeds(p, &["add", "f.py"]));
    assert!(git_succeeds(p, &["commit", "-qm", "Initial values"]));
    std::fs::write(p.join("f.py"), "a = 1\nb = 20\n").unwrap();
    let (author, message) = (
        "--author=Bo Chen <bo@example.com>",
        "Raise b to 20\n\nThe old limit overflowed.",
    );
    assert!(git_succeeds(p, &["commit", "-qa", author, "-m", message]));
    std::fs::write(p.join("f.py"), "a = 1\nb = 20\nc = 3\n").unwrap();
    let mut app = App::new(p.to_path_buf()).unwrap();
    app.editor.open(&p.join("f.py")).unwrap();
    app.focus_pane(Pane::Editor);
    app.editor.cursor_row = 1;
    app.sync_blame();
    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "the file's blame",
        || {
            app.drain_blame();
            app.editor.blame_lines.is_some()
        },
    );
    (tmp, app)
}

/// #1556: Copy Commit Hash for Line copies the full hash (refusing uncommitted
/// lines), hovering inline blame displays the full commit card and tracks/hides
/// with pointer motion, and clicking the blame or running Open Commit for Line
/// opens the commit's diff for the file.
#[test]
fn inline_blame_line_commands_and_hover_card() {
    use crate::widgets::command_palette::Command;
    use crossterm::event::{MouseButton, MouseEventKind};
    let (tmp, mut app) = blamed_line_app();
    let head = git_stdout_untrimmed(tmp.path(), &["rev-parse", "HEAD"]);

    app.run_command(Command::GitCopyLineCommitHash);
    assert_eq!(crate::clipboard::last_copy().as_deref(), Some(head.trim()));
    assert_eq!(app.status, format!("Copied commit hash {}", &head[..8]));
    app.editor.cursor_row = 2;
    app.run_command(Command::GitCopyLineCommitHash);
    assert_eq!(app.status, "Line 3 has uncommitted changes");
    assert_eq!(crate::clipboard::last_copy().as_deref(), Some(head.trim()));
    app.editor.cursor_row = 1;

    let (col, row) = draw_and_find(&mut app, 300, 44, "Raise").expect("line 2's blame is painted");
    app.handle_mouse(mouse(MouseEventKind::Moved, col, row));
    app.hover_at_cell(col, row);
    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "the commit's card",
        || {
            app.drain_blame_hover();
            app.hover.popup.is_some()
        },
    );
    let card = app.hover.popup.as_ref().unwrap().lines.join("\n");
    assert!(card.starts_with("Bo Chen <bo@example.com>\n"), "{card}");
    assert!(
        card.contains("Raise b to 20\n\nThe old limit overflowed."),
        "{card}"
    );
    app.handle_mouse(mouse(MouseEventKind::Moved, col + 3, row));
    assert!(app.hover.popup.is_some(), "card stays along the annotation");
    app.handle_mouse(mouse(MouseEventKind::Moved, col, row - 1));
    assert!(app.hover.popup.is_none(), "and goes off it");

    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), col, row));
    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "the commit's diff from click",
        || {
            app.drain_git_view();
            app.git_view_job.is_none()
        },
    );
    let diff = app.editor.diff.as_ref().expect("a click opens the commit");
    assert!(diff.right_lines.iter().any(|l| l == "b = 20"));

    // Open Commit for Line from the palette also opens the line's commit diff.
    let f_tab = app
        .editor
        .find_tab_with_path(&tmp.path().join("f.py"))
        .expect("f.py tab");
    app.editor.select(f_tab);
    app.editor.cursor_row = 1;
    app.run_command(Command::GitOpenLineCommit);
    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "the commit's diff",
        || {
            app.drain_git_view();
            app.git_view_job.is_none()
        },
    );
    let diff = app
        .editor
        .diff
        .as_ref()
        .expect("the commit opens as a diff");
    assert!(diff.left_lines.iter().any(|l| l == "b = 2"), "{diff:?}");
    assert!(diff.right_lines.iter().any(|l| l == "b = 20"), "{diff:?}");
    assert!(app.status.starts_with("Showing f.py at "), "{}", app.status);
}

/// #1079: inserting a line at the top of a blamed file refreshes inline blame
/// both while dirty (after the edit debounce via `git blame --contents -`) and
/// immediately on save (resetting `blame_fetched`), so untouched committed
/// lines keep their annotation without switching tabs.
#[test]
fn inline_blame_refreshes_after_inserting_a_line_while_dirty_and_on_save() {
    let tmp = make_committed_repo();
    let p = tmp.path();
    let f = p.join("f.py");
    std::fs::write(&f, "alpha = 1\nbeta = 2\ngamma = 3\n").unwrap();
    assert!(git_succeeds(p, &["add", "f.py"]));
    assert!(git_succeeds(
        p,
        &[
            "commit",
            "-qm",
            "add alpha beta gamma",
            "--author=Alice <alice@example.com>",
        ]
    ));

    let mut app = App::new(p.to_path_buf()).unwrap();
    app.editor.open(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.editor.cursor_row = 0;
    app.sync_blame();
    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "initial blame",
        || {
            app.drain_blame();
            app.editor.blame_lines.is_some()
        },
    );
    assert!(
        app.editor
            .current_line_blame_annotation()
            .is_some_and(|s| s.contains("Alice") && s.contains("add alpha beta gamma")),
        "precondition: line 1 shows Alice's blame"
    );

    // Insert a new first line without saving yet.
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    for ch in "import os".chars() {
        app.editor.insert_char(ch);
    }
    app.editor.insert_newline();
    assert!(app.editor.dirty);
    assert_eq!(app.editor.lines[1], "alpha = 1");

    // Simulate debounce elapsing so live `--contents -` blame fires while dirty.
    app.editor.last_edit_at =
        std::time::Instant::now().checked_sub(std::time::Duration::from_secs(1));
    app.sync_blame();
    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "live dirty blame",
        || {
            app.drain_blame();
            app.editor.blame_lines.as_ref().map(|b| b.len()) == Some(4)
        },
    );
    app.editor.cursor_row = 0;
    assert_eq!(
        app.editor.current_line_blame_annotation().as_deref(),
        Some("Uncommitted changes"),
        "newly inserted line shows Uncommitted changes while dirty"
    );
    app.editor.cursor_row = 1;
    assert!(
        app.editor
            .current_line_blame_annotation()
            .is_some_and(|s| s.contains("Alice") && s.contains("add alpha beta gamma")),
        "shifted committed line keeps Alice's blame while dirty: {:?}",
        app.editor.current_line_blame_annotation()
    );

    // Insert another line and immediately save (before debounce): save must
    // invalidate `blame_fetched` so `sync_blame` refreshes right away.
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    for ch in "import sys".chars() {
        app.editor.insert_char(ch);
    }
    app.editor.insert_newline();
    assert_eq!(app.editor.lines.len(), 5);
    app.save();
    assert!(!app.editor.dirty);
    assert!(
        app.blame_fetched.is_none(),
        "saving the active file must invalidate blame_fetched"
    );
    app.sync_blame();
    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "post-save blame",
        || {
            app.drain_blame();
            app.editor.blame_lines.as_ref().map(|b| b.len()) == Some(5)
        },
    );
    app.editor.cursor_row = 2;
    assert_eq!(app.editor.lines[2], "alpha = 1");
    assert!(
        app.editor
            .current_line_blame_annotation()
            .is_some_and(|s| s.contains("Alice") && s.contains("add alpha beta gamma")),
        "committed line shows Alice's blame again after save: {:?}",
        app.editor.current_line_blame_annotation()
    );
}

/// #1079: live dirty blame preserves CRLF line endings (so untouched lines in
/// a CRLF-committed file keep their commit attribution instead of turning into
/// "Uncommitted changes") and keeps at most one blame job in flight at a time.
#[test]
fn live_blame_preserves_crlf_and_coalesces_overlapping_requests() {
    let tmp = make_committed_repo();
    let p = tmp.path();
    assert!(git_succeeds(p, &["config", "core.autocrlf", "false"]));
    let f = p.join("win.txt");
    std::fs::write(&f, "line1\r\nline2\r\nline3\r\n").unwrap();
    assert!(git_succeeds(p, &["add", "win.txt"]));
    assert!(git_succeeds(
        p,
        &[
            "commit",
            "-qm",
            "crlf commit",
            "--author=Bob <bob@example.com>",
        ]
    ));

    let mut app = App::new(p.to_path_buf()).unwrap();
    app.editor.open(&f).unwrap();
    app.sync_blame();
    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "initial crlf blame",
        || {
            app.drain_blame();
            app.editor.blame_lines.is_some()
        },
    );

    // Edit only line 1 without saving; untouched lines 2 & 3 must keep Bob's
    // commit attribution because CRLF endings are preserved in `--contents -`.
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 5;
    app.editor.insert_char('!');
    app.editor.last_edit_at =
        std::time::Instant::now().checked_sub(std::time::Duration::from_secs(1));
    app.sync_blame();
    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "dirty crlf blame",
        || {
            app.drain_blame();
            app.blame_in_flight.is_none()
        },
    );
    app.editor.cursor_row = 0;
    assert_eq!(
        app.editor.current_line_blame_annotation().as_deref(),
        Some("Uncommitted changes")
    );
    app.editor.cursor_row = 1;
    assert!(
        app.editor
            .current_line_blame_annotation()
            .is_some_and(|s| s.contains("Bob") && s.contains("crlf commit")),
        "untouched CRLF line 2 must keep Bob's blame: {:?}",
        app.editor.current_line_blame_annotation()
    );

    // Single-flight coalescing: while a blame job is in flight, repeated edits
    // queue a single follow-up instead of spawning overlapping git processes.
    app.blame_in_flight = Some(app.blame_gen);
    let gen_before = app.blame_gen;
    app.editor.cursor_row = 0;
    app.editor.insert_char('?');
    app.editor.last_edit_at =
        std::time::Instant::now().checked_sub(std::time::Duration::from_secs(1));
    app.sync_blame();
    assert_eq!(
        app.blame_gen, gen_before,
        "must not spawn overlapping blame while one is in flight"
    );
    assert!(app.blame_refetch_queued, "follow-up refresh must be queued");

    // When the in-flight job settles, `drain_blame` launches the queued refresh.
    let _ = app
        .blame_tx
        .send((gen_before, f.clone(), crate::git::Blame::default()));
    app.drain_blame();
    assert!(
        app.blame_gen > gen_before && !app.blame_refetch_queued,
        "queued refresh should start once in-flight job completes"
    );
    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "coalesced follow-up blame",
        || {
            app.drain_blame();
            app.blame_in_flight.is_none()
        },
    );
}

/// #1556: a card git is still reading when another tab's blame comes up
/// under the resting pointer is the card of a commit no longer there: it
/// must not show over the new blame, whose own card shows instead.
#[test]
fn a_blame_card_for_a_commit_no_longer_under_the_pointer_is_dropped() {
    use crossterm::event::MouseEventKind;
    let (tmp, mut app) = blamed_line_app();
    let (p, g) = (tmp.path(), tmp.path().join("g.py"));
    std::fs::write(&g, "a = 1\nb = 20\n").unwrap();
    assert!(git_succeeds(p, &["add", "g.py"]));
    let author = "--author=Ann Lee <ann@example.com>";
    assert!(git_succeeds(p, &["commit", "-q", author, "-m", "Add g"]));
    let (col, row) = draw_and_find(&mut app, 300, 44, "Bo Chen").expect("f.py's blame is painted");
    app.handle_mouse(mouse(MouseEventKind::Moved, col, row));
    app.hover_at_cell(col, row);
    app.editor.open(&g).unwrap();
    app.editor.cursor_row = 1;
    app.sync_blame();
    crate::test_budget::await_spawned(
        std::time::Duration::from_millis(500),
        "g.py's blame",
        || {
            app.drain_blame();
            app.editor.blame_for.as_deref() == Some(g.as_path()) && app.editor.blame_lines.is_some()
        },
    );
    assert_eq!(
        draw_and_find(&mut app, 300, 44, "Ann Lee"),
        Some((col, row))
    );
    crate::test_budget::await_spawned(std::time::Duration::from_millis(500), "f.py's card", || {
        app.drain_blame_hover();
        app.blame_hover.is_none() || app.hover.popup.is_some()
    });
    assert!(
        app.hover.popup.is_none(),
        "f.py's card shows over g.py's blame"
    );
    app.hover_at_cell(col, row);
    crate::test_budget::await_spawned(std::time::Duration::from_millis(500), "g.py's card", || {
        app.drain_blame_hover();
        app.hover.popup.is_some()
    });
    let card = app.hover.popup.as_ref().unwrap().lines.join("\n");
    assert!(card.starts_with("Ann Lee <ann@example.com>\n"), "{card}");
}

/// The issue's repo (#1627): `main` has "init app" and "update readme";
/// `feature`, off "init app", has "fix crash on empty input" (appends to
/// `app.txt`) and "add feature flag". HEAD is `main`.
fn commit_actions_repo() -> tempfile::TempDir {
    let tmp = make_committed_repo();
    let p = tmp.path();
    std::fs::write(p.join("app.txt"), "a\n").unwrap();
    assert!(git_succeeds(p, &["add", "."]) && git_succeeds(p, &["commit", "-qm", "init app"]));
    assert!(git_succeeds(p, &["checkout", "-qb", "feature"]));
    std::fs::write(p.join("app.txt"), "a\nfix\n").unwrap();
    assert!(git_succeeds(
        p,
        &["commit", "-qam", "fix crash on empty input"]
    ));
    std::fs::write(p.join("f.txt"), "f\n").unwrap();
    assert!(
        git_succeeds(p, &["add", "."]) && git_succeeds(p, &["commit", "-qm", "add feature flag"])
    );
    assert!(git_succeeds(p, &["checkout", "-q", "main"]));
    std::fs::write(p.join("b.txt"), "b\n").unwrap();
    assert!(git_succeeds(p, &["add", "."]) && git_succeeds(p, &["commit", "-qm", "update readme"]));
    tmp
}

/// An app on `p` with Source Control showing and the COMMITS graph drawn
/// from the repo's real history.
fn commit_graph_app(p: &std::path::Path) -> App {
    let mut app = App::new(p.to_path_buf()).unwrap();
    app.sidebar_view = SidebarView::SourceControl;
    app.show_tree = true;
    app.source_control.status.in_repo = true;
    app.commit_graph
        .set_rows(crate::git::layout_graph(crate::git::commit_graph(p, 100)));
    draw(&mut app, 110, 44);
    app
}

/// Whether COMMITS, drawn, shows the commit whose summary is `summary`.
fn commits_show(app: &mut App, summary: &str) -> bool {
    draw(app, 110, 44);
    let area = app.commit_graph.last_area;
    (area.y..area.y + area.height).any(|y| {
        app.commit_graph
            .commit_at(y)
            .is_some_and(|c| c.summary == summary)
    })
}

/// The ref labels COMMITS, drawn, shows on the commit whose summary is
/// `summary`.
fn commit_refs(app: &mut App, summary: &str) -> Vec<String> {
    draw(app, 110, 44);
    let area = app.commit_graph.last_area;
    (area.y..area.y + area.height)
        .find_map(|y| {
            app.commit_graph
                .commit_at(y)
                .filter(|c| c.summary == summary)
                .map(|c| c.refs.clone())
        })
        .unwrap_or_default()
}

/// One pass of the main loop's file, git and Explorer steps.
fn run_git_ticks(app: &mut App) {
    app.poll_filesystem_changes();
    app.try_install_pending_init();
    app.sync_explorer_panels();
}

/// #2577: a checkout to a new branch at the same commit and a commit made
/// outside croft both reach COMMITS without touching tracked working files.
#[test]
fn outside_commit_and_checkout_reach_commits_graph() {
    let tmp = commit_actions_repo();
    let p = tmp.path();
    let mut app = App::new(p.to_path_buf()).unwrap();
    app.show_tree = true;
    app.set_sidebar_view(SidebarView::SourceControl);
    crate::test_budget::await_spawned(
        std::time::Duration::from_secs(5),
        "COMMITS to label HEAD with main",
        || {
            run_git_ticks(&mut app);
            commit_refs(&mut app, "update readme")
                .iter()
                .any(|r| r == "HEAD -> main")
        },
    );
    crate::test_budget::await_spawned(
        std::time::Duration::from_secs(5),
        "the first status",
        || {
            run_git_ticks(&mut app);
            app.git.status().head_oid.is_some()
        },
    );

    app.git.refresh_if_git_moved(true);
    assert!(git_succeeds(p, &["checkout", "-q", "-b", "fresh"]));
    crate::test_budget::await_spawned(
        std::time::Duration::from_secs(5),
        "COMMITS to label HEAD with the new branch",
        || {
            run_git_ticks(&mut app);
            std::thread::sleep(std::time::Duration::from_millis(10));
            commit_refs(&mut app, "update readme")
                .iter()
                .any(|r| r == "HEAD -> fresh")
        },
    );

    app.git.refresh_if_git_moved(true);
    assert!(git_succeeds(
        p,
        &["commit", "-q", "--allow-empty", "-m", "made outside"]
    ));
    crate::test_budget::await_spawned(
        std::time::Duration::from_secs(5),
        "COMMITS to show the outside commit",
        || {
            run_git_ticks(&mut app);
            std::thread::sleep(std::time::Duration::from_millis(10));
            commits_show(&mut app, "made outside")
        },
    );
}

/// Right-click the COMMITS row whose summary is `summary`.
fn right_click_commit(app: &mut App, summary: &str) {
    use crossterm::event::{MouseButton, MouseEventKind};
    let (y, _) = commit_row_at(app, summary);
    let area = app.commit_graph.last_area;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Right),
        area.x + 4,
        y,
    ));
}

/// Pick `label` from the open context menu, or `label` inside the
/// submenu `sub`, and run it.
fn pick_commit_menu(app: &mut App, sub: Option<&str>, label: &str) {
    let menu = app.context_menu.take().expect("a context menu is open");
    let items = match sub {
        None => &menu.items,
        Some(sub) => menu
            .items
            .iter()
            .find_map(|e| match e {
                MenuEntry::Submenu { label: l, items } if l == sub => Some(items),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {sub} submenu")),
    };
    let action = menu_action_of(items, label)
        .unwrap_or_else(|| panic!("no {label} in {:?}", menu_labels(items)))
        .clone();
    app.dispatch_menu_action(action, menu.target_dir.clone());
}

/// 找到 COMMITS 中摘要为 `summary` 的行及其 commit，并确保刚绘制过。
fn commit_row_at(app: &mut App, summary: &str) -> (u16, crate::git::GraphCommit) {
    draw(app, 110, 44);
    let area = app.commit_graph.last_area;
    (area.y..area.y + area.height)
        .find_map(|y| {
            app.commit_graph
                .commit_at(y)
                .filter(|c| c.summary == summary)
                .map(|c| (y, c.clone()))
        })
        .unwrap_or_else(|| panic!("{summary} is drawn in COMMITS"))
}

/// 用给定修饰键点击 COMMITS 行（Ctrl/SUPER 即比较手势）。
fn click_commit_row(app: &mut App, summary: &str, modifiers: KeyModifiers) {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let (y, _) = commit_row_at(app, summary);
    let x = app.commit_graph.last_area.x + 4;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers,
    });
}

/// COMMITS 顶部固定 working tree 行的屏幕 y（确保刚绘制过）。
fn working_tree_row_at(app: &mut App) -> u16 {
    draw(app, 110, 44);
    let area = app.commit_graph.last_area;
    (area.y..area.bottom())
        .find(|&y| app.commit_graph.working_tree_at(y))
        .unwrap_or_else(|| panic!("working tree row is drawn in COMMITS"))
}

/// 用给定修饰键点击固定的 working tree 行（Ctrl/SUPER 即比较手势）。
fn click_working_tree_row(app: &mut App, modifiers: KeyModifiers) {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let y = working_tree_row_at(app);
    let x = app.commit_graph.last_area.x + 4;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers,
    });
}

fn finish_git_view(app: &mut App, what: &str) {
    crate::test_budget::await_spawned(std::time::Duration::from_secs(10), what, || {
        app.drain_git_view();
        app.git_view_job.is_none()
    });
}

/// 线性历史三个 commit，外加暂存、未暂存与未跟踪改动，供提交比较测试使用。
fn commit_compare_repo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    std::fs::write(p.join("f.txt"), "one\n").unwrap();
    assert!(git_succeeds(p, &["add", "."]) && git_succeeds(p, &["commit", "-qm", "first commit"]));
    std::fs::write(p.join("f.txt"), "one\ntwo\n").unwrap();
    assert!(git_succeeds(p, &["commit", "-qam", "second commit"]));
    std::fs::write(p.join("f.txt"), "one\ntwo\nthree\n").unwrap();
    assert!(git_succeeds(p, &["commit", "-qam", "third commit"]));
    // 暂存新文件、未暂存修改已跟踪文件，再加未跟踪文件。
    std::fs::write(p.join("extra.txt"), "staged\n").unwrap();
    assert!(git_succeeds(p, &["add", "extra.txt"]));
    std::fs::write(p.join("f.txt"), "one\nTWO\nthree\n").unwrap();
    std::fs::write(p.join("untracked.txt"), "UNTRACKED\n").unwrap();
    tmp
}

/// #1627: right-clicking the COMMITS header opens no commit menu, while
/// right-clicking a commit row exposes all eight actions and runs Cherry-Pick,
/// Revert, Create Tag Here, Create Branch Here, and Checkout (Detached).
#[test]
fn commit_graph_context_menu_actions_branch_tag_cherry_pick_revert_and_detach() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let tmp = commit_actions_repo();
    let p = tmp.path();
    let update_readme = git_stdout(p, &["rev-parse", "HEAD"]);
    let fix_crash = git_stdout(p, &["rev-parse", "feature~1"]);
    let feat_tip = git_stdout(p, &["rev-parse", "feature"]);
    let mut app = commit_graph_app(p);

    // Header row is not a commit.
    let area = app.commit_graph.last_area;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Right),
        area.x + 4,
        area.y,
    ));
    assert!(
        app.context_menu
            .as_ref()
            .is_none_or(|m| !menu_labels(&m.items).contains(&"Cherry-Pick")),
        "the header is not a commit"
    );

    // Menu labels + Cherry-Pick.
    right_click_commit(&mut app, "fix crash on empty input");
    let labels: Vec<&str> = menu_labels(&app.context_menu.as_ref().unwrap().items)
        .into_iter()
        .filter(|l| *l != "---")
        .collect();
    let copy_hash_label = format!("Copy Commit Hash ({fix_crash})");
    assert_eq!(
        labels,
        [
            "Cherry-Pick",
            "Revert",
            "Checkout (Detached)",
            "Create Branch Here...",
            "Create Tag Here...",
            "Reset Current Branch to Here",
            copy_hash_label.as_str(),
            "Copy Commit Message",
            "Compare with Working Tree",
            "Select for Compare",
            // fix crash 是 feature 的历史中间提交（UI 上不显示分支徽标），
            // 但它属于 feature 分支历史，菜单项列出包含它的分支。
            "Show Only This Commit's Branch (feature)",
        ]
    );
    pick_commit_menu(&mut app, None, "Cherry-Pick");
    wait_for_git_net(&mut app);
    assert_eq!(
        git_stdout(p, &["log", "-1", "--format=%s"]),
        "fix crash on empty input"
    );
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD~1"]), update_readme);
    assert_eq!(git_stdout(p, &["branch", "--show-current"]), "main");
    assert_eq!(
        std::fs::read_to_string(p.join("app.txt")).unwrap(),
        "a\nfix\n"
    );
    assert!(app.status.starts_with("Cherry-picked"), "{}", app.status);

    // Revert.
    right_click_commit(&mut app, "update readme");
    pick_commit_menu(&mut app, None, "Revert");
    wait_for_git_net(&mut app);
    assert_eq!(
        git_stdout(p, &["log", "-1", "--format=%s"]),
        "Revert \"update readme\""
    );
    assert!(
        git_stdout(p, &["log", "-1", "--format=%b"])
            .contains(&format!("This reverts commit {update_readme}")),
    );
    assert!(!p.join("b.txt").exists());

    // Create Tag Here leaves HEAD untouched.
    let head_before_tag = git_stdout(p, &["rev-parse", "HEAD"]);
    right_click_commit(&mut app, "add feature flag");
    pick_commit_menu(&mut app, None, "Create Tag Here...");
    append_and_submit_prompt(&mut app, "v0.1");
    wait_for_git_net(&mut app);
    assert_eq!(git_stdout(p, &["rev-parse", "v0.1^{commit}"]), feat_tip);
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), head_before_tag);

    // Create Branch Here points the branch at the clicked commit and checks it out.
    right_click_commit(&mut app, "fix crash on empty input");
    pick_commit_menu(&mut app, None, "Create Branch Here...");
    append_and_submit_prompt(&mut app, "hotfix");
    assert_eq!(git_stdout(p, &["rev-parse", "hotfix"]), fix_crash);
    assert_eq!(git_stdout(p, &["branch", "--show-current"]), "hotfix");

    // Checkout (Detached) moves HEAD to the clicked commit on no branch.
    right_click_commit(&mut app, "fix crash on empty input");
    pick_commit_menu(&mut app, None, "Checkout (Detached)");
    wait_for_git_net(&mut app);
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), fix_crash);
    assert_eq!(git_stdout(p, &["branch", "--show-current"]), "");
}

/// Copy Commit Hash 的菜单标签走 `Copy Commit Hash ({})` 翻译模板，替换后
/// 括号里保留该 commit 的真实完整 hash。
#[test]
fn commit_graph_copy_hash_label_translates_with_the_full_commit_hash() {
    let tmp = commit_actions_repo();
    let p = tmp.path();
    let fix_crash = git_stdout(p, &["rev-parse", "feature~1"]);
    let mut app = commit_graph_app(p);
    let catalog = r#"{"Copy Commit Hash ({})": "Commit-Hash kopieren ({})"}"#;
    let label = crate::i18n::with_test_catalog(catalog, || {
        right_click_commit(&mut app, "fix crash on empty input");
        app.context_menu
            .as_ref()
            .expect("右键打开 commit 菜单")
            .items
            .iter()
            .find_map(|item| match item {
                MenuEntry::Item { label, .. } if label.contains(&fix_crash) => {
                    Some(label.clone())
                }
                _ => None,
            })
            .expect("菜单里有带完整 hash 的 Copy Commit Hash 项")
    });
    assert_eq!(label, format!("Commit-Hash kopieren ({fix_crash})"));
}

/// #1627: a cherry-pick that conflicts stops with `CHERRY_PICK_HEAD`, so
/// Git: Continue / Abort take it from there; Abort puts HEAD back.
#[test]
fn a_conflicting_cherry_pick_from_the_graph_stops_for_continue_or_abort() {
    use crate::git::RepoOp;
    let tmp = diverged_repo();
    let p = tmp.path();
    let before = git_stdout(p, &["rev-parse", "HEAD"]);
    let mut app = commit_graph_app(p);
    right_click_commit(&mut app, "feat");
    pick_commit_menu(&mut app, None, "Cherry-Pick");
    wait_for_git_net(&mut app);
    assert_eq!(crate::git::repo_operation(p), Some(RepoOp::CherryPick));
    assert!(p.join(".git/CHERRY_PICK_HEAD").exists());
    app.run_command(crate::widgets::command_palette::Command::GitAbortOperation);
    assert_eq!(crate::git::repo_operation(p), None, "{}", app.status);
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), before);
}

/// #1627: Reset Current Branch to Here runs Soft and Mixed immediately,
/// requires a second ask for Hard (never carrying a warning across commits),
/// and discards dirty work on the confirming Hard ask.
#[test]
fn commit_graph_reset_soft_mixed_and_hard_double_ask() {
    let tmp = commit_actions_repo();
    let p = tmp.path();
    let head = git_stdout(p, &["rev-parse", "HEAD"]);
    let target = git_stdout(p, &["rev-parse", "main~1"]);
    let mut app = commit_graph_app(p);
    let reset = |app: &mut App, commit: &str, mode: &str| {
        right_click_commit(app, commit);
        pick_commit_menu(app, Some("Reset Current Branch to Here"), mode);
        wait_for_git_net(app);
    };

    // A warned hard reset does not carry over to another commit; mixed resets at once.
    reset(&mut app, "init app", "Hard (discard changes)");
    reset(&mut app, "init", "Hard (discard changes)");
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), head);
    reset(&mut app, "init app", "Mixed (keep changes unstaged)");
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), target);

    // Soft reset keeps the undone commit's changes staged.
    git_ok(p, &["reset", "-q", "--hard", &head]);
    reset(&mut app, "init app", "Soft (keep changes staged)");
    assert_eq!(git_stdout(p, &["rev-parse", "main"]), target);
    assert_eq!(git_stdout(p, &["diff", "--cached", "--name-only"]), "b.txt");

    // Hard reset with dirty work warns first and discards only on the second ask.
    git_ok(p, &["reset", "-q", "--hard", &head]);
    std::fs::write(p.join("app.txt"), "a\nunsaved work\n").unwrap();
    reset(&mut app, "init app", "Hard (discard changes)");
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), head);
    assert_eq!(
        std::fs::read_to_string(p.join("app.txt")).unwrap(),
        "a\nunsaved work\n"
    );
    assert!(app.status.contains("again"), "{}", app.status);
    reset(&mut app, "init app", "Hard (discard changes)");
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), target);
    assert_eq!(std::fs::read_to_string(p.join("app.txt")).unwrap(), "a\n");
}

/// #1627 negative: a warned hard reset warns afresh if working-tree edits,
/// the checked-out branch, or staged blob content (even with unchanged `MM`
/// status) change before the second ask.
#[test]
fn warned_hard_reset_re_warns_after_new_work_branch_switch_or_index_change() {
    let tmp = commit_actions_repo();
    let p = tmp.path();
    let head = git_stdout(p, &["rev-parse", "HEAD"]);
    let target = git_stdout(p, &["rev-parse", "main~1"]);
    assert!(git_succeeds(p, &["branch", "other"]));
    std::fs::write(p.join("app.txt"), "a\nfirst\n").unwrap();
    let mut app = commit_graph_app(p);
    let hard = |app: &mut App| {
        right_click_commit(app, "init app");
        pick_commit_menu(
            app,
            Some("Reset Current Branch to Here"),
            "Hard (discard changes)",
        );
        wait_for_git_net(app);
    };

    // New working-tree edits invalidate the earlier warning.
    hard(&mut app);
    std::fs::write(p.join("app.txt"), "a\nfirst\nand much newer work\n").unwrap();
    hard(&mut app);
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), head);
    assert_eq!(
        std::fs::read_to_string(p.join("app.txt")).unwrap(),
        "a\nfirst\nand much newer work\n"
    );
    assert!(app.status.contains("again"), "{}", app.status);

    // Switching to another branch at the same commit invalidates the warning.
    assert!(git_succeeds(p, &["switch", "-q", "other"]));
    hard(&mut app);
    assert_eq!(git_stdout(p, &["rev-parse", "other"]), head);
    assert_eq!(git_stdout(p, &["rev-parse", "main"]), head);
    assert!(app.status.contains("again"), "{}", app.status);

    // Restaging different index content with identical `MM` status invalidates too.
    assert!(git_succeeds(p, &["switch", "-q", "main"]));
    std::fs::write(p.join("app.txt"), "a\nstaged\n").unwrap();
    assert!(git_succeeds(p, &["add", "app.txt"]));
    std::fs::write(p.join("app.txt"), "a\nstaged\nunstaged\n").unwrap();
    hard(&mut app);
    std::fs::write(p.join(".git/restaged"), "a\nrestaged\n").unwrap();
    let blob = git_stdout(p, &["hash-object", "-w", ".git/restaged"]);
    let status = git_stdout(p, &["status", "--porcelain"]);
    assert!(git_succeeds(
        p,
        &[
            "update-index",
            "--cacheinfo",
            &format!("100644,{blob},app.txt")
        ]
    ));
    assert_eq!(git_stdout(p, &["status", "--porcelain"]), status);
    hard(&mut app);
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), head);
    assert!(app.status.contains("again"), "{}", app.status);

    // With nothing changed since that fresh warning, the next ask resets.
    hard(&mut app);
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), target);
}

/// 提交比较右键菜单：Compare with Working Tree 进入该 commit 与 working tree
/// 的比较详情（COMMIT 只读、CHANGES 含暂存/未暂存跟踪修改、不含未跟踪文件），
/// 点击 CHANGES 文件打开左为 commit 版本、右为 working 文件的 diffview；
/// Select for Compare 只设基准与高亮，右键基准显示 Unselect for Compare 可
/// 取消；Compare with Selected 显示基准短 hash 并打开两个 commit 的比较，
/// 两个 commit 都保留高亮。
#[test]
fn commit_graph_menu_compares_with_working_tree_and_between_commits() {
    use crate::widgets::diff::DiffSource;
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let first = commit_row_at(&mut app, "first commit").1;
    let second = commit_row_at(&mut app, "second commit").1;
    let third = commit_row_at(&mut app, "third commit").1;
    let root = app.scm_root();

    // 无基准时的菜单：新比较项，但没有 Compare with Selected。
    right_click_commit(&mut app, "first commit");
    let labels = menu_labels(&app.context_menu.as_ref().unwrap().items);
    assert!(labels.contains(&"Compare with Working Tree"), "{labels:?}");
    assert!(labels.contains(&"Select for Compare"), "{labels:?}");
    assert!(
        !labels
            .iter()
            .any(|l| l.starts_with("Compare with Selected")),
        "{labels:?}"
    );

    // Compare with Working Tree：进入详情，COMMIT 只读显示 message，CHANGES
    // 含暂存 + 未暂存跟踪修改、不含未跟踪文件；不打开整份 git diff 标签。
    pick_commit_menu(&mut app, None, "Compare with Working Tree");
    finish_git_view(&mut app, "the working-tree compare detail");
    assert_eq!(
        app.status,
        format!("Showing changes {}..working tree", first.short_hash)
    );
    assert!(
        app.editor.path.is_none(),
        "Compare with Working Tree 不打开整份 diff 标签"
    );
    assert!(
        app.commit_graph.selected_commit().is_none(),
        "比较动作不改变选中行"
    );
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("进入与 working tree 比较详情");
    assert!(matches!(
        &detail.mode,
        crate::widgets::source_control::CommitDetailMode::WorkingTree { hash, short }
            if hash == &first.hash && short == &first.short_hash
    ));
    assert_eq!(
        detail.mode.short_label(),
        format!("{}..working tree", first.short_hash)
    );
    assert_eq!(detail.messages.len(), 1);
    assert_eq!(detail.messages[0].short, first.short_hash);
    assert_eq!(detail.messages[0].text, "first commit");
    let meta = detail
        .meta
        .as_ref()
        .expect("working tree 比较详情加载提交人与提交时间");
    assert_eq!(meta.author, "a");
    assert!(meta.timestamp > 0);
    let paths: Vec<&str> = detail.entries.iter().map(|e| e.path.as_str()).collect();
    assert!(paths.contains(&"f.txt"), "{paths:?}");
    assert!(paths.contains(&"extra.txt"), "{paths:?}");
    assert!(
        !paths.iter().any(|p| p.contains("untracked")),
        "未跟踪文件不参与比较：{paths:?}"
    );

    // 点击 CHANGES 文件打开单文件 diff：左 = commit 版本、右 = working 文件。
    let f_idx = detail
        .entries
        .iter()
        .position(|e| e.path == "f.txt")
        .unwrap();
    app.open_source_control_entry(f_idx);
    assert!(app.git_view_job.is_some(), "单文件 diff 后台加载");
    finish_git_view(&mut app, "the working-tree single-file diff");
    let file_label = format!("f.txt @ {}..working tree", first.short_hash);
    assert_eq!(app.editor.path, Some(root.join("f.txt")));
    assert_eq!(app.status, format!("Showing {file_label}"));
    assert!(matches!(app.focus, Pane::Editor));
    let diff = app
        .editor
        .diff
        .as_ref()
        .expect("与 working tree 比较的单文件 diff 打开");
    assert_eq!(diff.left_lines, ["one"]);
    assert_eq!(diff.right_lines, ["one", "TWO", "three"]);
    assert_eq!(
        diff.left_title.as_deref(),
        Some(format!("f.txt @ {}", first.short_hash).as_str())
    );
    assert_eq!(diff.right_title.as_deref(), Some("f.txt @ working tree"));
    assert_eq!(diff.right_path, root.join("f.txt"));
    assert!(matches!(diff.source, DiffSource::WorkingCompare { .. }));
    let pair = diff
        .working_compare
        .as_ref()
        .expect("单文件 diff 带显式 working 比较来源");
    assert_eq!(
        pair.left.label,
        PathBuf::from(format!("f.txt @ {}", first.short_hash))
    );
    assert_eq!(
        pair.left.source,
        crate::widgets::diff::DiffSideSource::Git {
            root: root.clone(),
            rev: first.hash.clone(),
            rel: String::from("f.txt"),
        }
    );
    assert_eq!(pair.right.label, PathBuf::from("f.txt @ working tree"));
    assert_eq!(pair.right.working_path, root.join("f.txt"));
    assert_eq!(
        pair.right.source,
        crate::widgets::diff::DiffSideSource::File(root.join("f.txt"))
    );

    // 再次发起同一比较仍进入详情，不新增标签页、不切走当前文件 diff。
    let tabs_after_first = app.editor.tab_count();
    right_click_commit(&mut app, "first commit");
    pick_commit_menu(&mut app, None, "Compare with Working Tree");
    finish_git_view(&mut app, "the repeated working-tree compare detail");
    assert_eq!(
        app.status,
        format!("Showing changes {}..working tree", first.short_hash)
    );
    assert_eq!(app.editor.tab_count(), tabs_after_first, "不新增标签页");
    assert_eq!(app.editor.path, Some(root.join("f.txt")));

    // Select for Compare：设置基准并清旧对象，不改选中、不切标签。
    let active_before_select = app.editor.path.clone();
    right_click_commit(&mut app, "second commit");
    pick_commit_menu(&mut app, None, "Select for Compare");
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(app.commit_graph.compare_peer(), None);
    assert!(app.commit_graph.selected_commit().is_none());
    assert_eq!(app.editor.path, active_before_select, "Select 不打开补丁");
    assert_eq!(
        app.status,
        format!("Selected {} for compare", second.short_hash)
    );

    // 右键基准自身：显示 Unselect for Compare 而非 Select for Compare，
    // 且不出现 Compare with Selected。
    right_click_commit(&mut app, "second commit");
    let labels = menu_labels(&app.context_menu.as_ref().unwrap().items);
    assert!(labels.contains(&"Unselect for Compare"), "{labels:?}");
    assert!(!labels.contains(&"Select for Compare"), "{labels:?}");
    assert!(
        !labels
            .iter()
            .any(|l| l.starts_with("Compare with Selected")),
        "{labels:?}"
    );

    // Unselect for Compare：只清除基准与高亮，不改选中行、不切标签。
    pick_commit_menu(&mut app, None, "Unselect for Compare");
    assert_eq!(app.commit_graph.compare_anchor(), None);
    assert_eq!(app.commit_graph.compare_peer(), None);
    assert!(app.commit_graph.selected_commit().is_none());
    assert_eq!(app.editor.path, active_before_select, "Unselect 不切标签");
    assert_eq!(
        app.status,
        format!("Unselected {} for compare", second.short_hash)
    );

    // 取消选择后右键恢复 Select for Compare，没有 Unselect / Compare with Selected；
    // 再选中 second 供下面的 Compare with Selected 使用。
    right_click_commit(&mut app, "second commit");
    let labels = menu_labels(&app.context_menu.as_ref().unwrap().items);
    assert!(labels.contains(&"Select for Compare"), "{labels:?}");
    assert!(!labels.contains(&"Unselect for Compare"), "{labels:?}");
    assert!(
        !labels
            .iter()
            .any(|l| l.starts_with("Compare with Selected")),
        "{labels:?}"
    );
    pick_commit_menu(&mut app, None, "Select for Compare");
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(app.commit_graph.compare_peer(), None);

    // 右键第三个 commit：动态标签带基准短 hash，执行后进入两 commit 的
    // 比较详情（COMMIT 只读显示两条 message，CHANGES 列出差异文件），
    // 不打开整对 diff 标签；点击文件才打开单文件 diffview。
    right_click_commit(&mut app, "third commit");
    let cs_label = format!("Compare with Selected ({})", second.short_hash);
    let labels = menu_labels(&app.context_menu.as_ref().unwrap().items);
    assert!(labels.contains(&cs_label.as_str()), "{labels:?}");
    pick_commit_menu(&mut app, None, &cs_label);
    assert_eq!(
        app.commit_graph.compare_peer(),
        None,
        "比较成功前不设置 peer 高亮"
    );
    finish_git_view(&mut app, "the between-commits detail");
    assert_eq!(
        app.status,
        format!(
            "Showing changes {}..{}",
            second.short_hash, third.short_hash
        )
    );
    assert_eq!(
        app.editor.path, active_before_select,
        "比较两个 commit 不再自动打开整对 diff 标签"
    );
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("Compare with Selected 进入比较详情");
    assert!(matches!(
        &detail.mode,
        crate::widgets::source_control::CommitDetailMode::Compare {
            left,
            right,
            ..
        } if left == &second.hash && right == &third.hash
    ));
    assert_eq!(
        detail
            .messages
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        vec!["second commit", "third commit"]
    );
    assert!(
        detail.meta.is_none(),
        "两 commit 比较没有单一提交人/时间元信息"
    );
    assert!(detail.entries.iter().any(|e| e.path == "f.txt"));
    // Compare with Selected 成功后保留基准并设置 peer 高亮，可继续下一次比较。
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_peer().map(|c| c.hash.as_str()),
        Some(third.hash.as_str())
    );
    assert!(app.commit_graph.selected_commit().is_none());

    // 点击比较详情 CHANGES 里的文件才打开单文件 diffview，标签带两短 hash。
    let f_idx = app
        .source_control
        .detail
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|e| e.path == "f.txt")
        .unwrap();
    app.open_source_control_entry(f_idx);
    finish_git_view(&mut app, "the between-commits single-file diff");
    let file_label = format!("f.txt @ {}..{}", second.short_hash, third.short_hash);
    assert_eq!(app.editor.path.as_deref(), Some(Path::new(&file_label)));
    assert_eq!(app.status, format!("Showing {file_label}"));
    assert!(matches!(app.focus, Pane::Editor));
    let file_diff = app.editor.diff.as_ref().expect("单文件比较 diff 打开");
    assert!(
        file_diff.right_lines.iter().any(|l| l == "three"),
        "{:?}",
        file_diff.right_lines
    );
    let expected_left = format!("f.txt @ {}", second.short_hash);
    let expected_right = format!("f.txt @ {}", third.short_hash);
    assert_eq!(file_diff.left_title.as_deref(), Some(expected_left.as_str()));
    assert_eq!(file_diff.right_title.as_deref(), Some(expected_right.as_str()));
    assert_eq!(file_diff.source, DiffSource::Static);

    // 基准仍选中：右键基准显示 Unselect for Compare；右键其他行仍有
    // Compare with Selected (second)。
    right_click_commit(&mut app, "second commit");
    let labels = menu_labels(&app.context_menu.as_ref().unwrap().items);
    assert!(labels.contains(&"Unselect for Compare"), "{labels:?}");
    assert!(!labels.contains(&"Select for Compare"), "{labels:?}");
    app.context_menu = None;
    right_click_commit(&mut app, "first commit");
    let labels = menu_labels(&app.context_menu.as_ref().unwrap().items);
    assert!(labels.contains(&cs_label.as_str()), "{labels:?}");

    // 新的 Select for Compare 覆盖基准并清掉旧 peer。
    pick_commit_menu(&mut app, None, "Select for Compare");
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(first.hash.as_str())
    );
    assert_eq!(app.commit_graph.compare_peer(), None);
}

/// Ctrl/Super+点击比较：无选中时等同普通点击进入单 commit 详情；有选中时
/// 选中行保持主高亮、点击行只作次级高亮，进入两 commit 的比较详情（不打开
/// 点击行的补丁或整对 diff 标签）；普通点击清 peer 保留 anchor。
#[test]
fn ctrl_click_commits_compares_without_moving_selection() {
    use crate::widgets::source_control::CommitDetailMode;
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let first = commit_row_at(&mut app, "first commit").1;
    let second = commit_row_at(&mut app, "second commit").1;
    let third = commit_row_at(&mut app, "third commit").1;

    // 无选中行：Ctrl+点击等同普通点击，进入单 commit 详情、不设比较状态。
    click_commit_row(&mut app, "first commit", KeyModifiers::CONTROL);
    finish_git_view(&mut app, "the first commit detail");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(first.hash.as_str())
    );
    assert_eq!(app.commit_graph.compare_anchor(), None);
    assert_eq!(app.commit_graph.compare_peer(), None);
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("进入单 commit 详情");
    assert_eq!(detail.mode.short_label(), first.short_hash);
    assert!(detail.messages.iter().any(|m| m.text == "first commit"));
    assert_eq!(app.status, format!("Showing commit {}", first.short_hash));
    assert!(
        app.editor.path.is_none(),
        "单 commit 详情不再打开旧的 commit 补丁标签"
    );

    // Ctrl+点击第三个 commit：以选中 first 为左、third 为右比较，选中不变。
    click_commit_row(&mut app, "third commit", KeyModifiers::CONTROL);
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(first.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_anchor(),
        None,
        "比较成功前不设置基准"
    );
    assert_eq!(
        app.commit_graph.compare_peer(),
        None,
        "比较成功前不设置比较对象"
    );
    finish_git_view(&mut app, "the ctrl-click between-commits detail");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(first.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(first.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_peer().map(|c| c.hash.as_str()),
        Some(third.hash.as_str())
    );
    let detail = app.source_control.detail.as_ref().expect("进入比较详情");
    assert!(matches!(
        &detail.mode,
        CommitDetailMode::Compare { left, right, .. }
            if left == &first.hash && right == &third.hash
    ));
    assert_eq!(
        detail
            .messages
            .iter()
            .map(|m| m.short.as_str())
            .collect::<Vec<_>>(),
        vec![first.short_hash.as_str(), third.short_hash.as_str()]
    );
    assert_eq!(
        app.status,
        format!("Showing changes {}..{}", first.short_hash, third.short_hash)
    );
    assert!(matches!(app.focus, Pane::Tree));
    assert!(
        app.editor.path.is_none(),
        "比较详情不自动打开整对 diff 标签"
    );

    // 普通点击第二行：选中改到 second、清 peer，但保留 anchor（first），
    // 进入 second 的单 commit 详情。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(first.hash.as_str())
    );
    assert_eq!(app.commit_graph.compare_peer(), None);
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("进入第二提交详情");
    assert_eq!(detail.mode.short_label(), second.short_hash);
    assert_eq!(app.status, format!("Showing commit {}", second.short_hash));

    // SUPER（Cmd）同样可触发；比较成功后锚点改为当前选中的 second。
    click_commit_row(&mut app, "third commit", KeyModifiers::SUPER);
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(first.hash.as_str()),
        "比较成功前保留旧基准"
    );
    assert_eq!(
        app.commit_graph.compare_peer(),
        None,
        "比较成功前不设置比较对象"
    );
    finish_git_view(&mut app, "the cmd-click between-commits detail");
    let detail = app.source_control.detail.as_ref().expect("进入比较详情");
    assert!(matches!(
        &detail.mode,
        CommitDetailMode::Compare { left, right, .. }
            if left == &second.hash && right == &third.hash
    ));
    assert_eq!(
        app.status,
        format!(
            "Showing changes {}..{}",
            second.short_hash, third.short_hash
        )
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_peer().map(|c| c.hash.as_str()),
        Some(third.hash.as_str())
    );

    // Ctrl+点击当前选中的同一行：不发比较，按普通点击进入该 commit 详情，
    // 清 peer 并保留 anchor（second）。
    click_commit_row(&mut app, "second commit", KeyModifiers::CONTROL);
    finish_git_view(&mut app, "the same-row ctrl-click detail");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(app.commit_graph.compare_peer(), None);
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("进入第二提交详情");
    assert_eq!(detail.mode.short_label(), second.short_hash);
    assert_eq!(app.status, format!("Showing commit {}", second.short_hash));
    assert!(
        !app.status.contains("Showing changes"),
        "同一行 Ctrl+点击不发起比较：{}",
        app.status
    );
}

/// 顶部固定 working tree 行：点击回到工作区视图（COMMIT 可编辑、CHANGES 为
/// 工作区改动），并取消进行中的 commit 详情加载；该行始终位于所有 commit 之前。
#[test]
fn working_tree_row_click_returns_to_editable_worktree_view() {
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let wt_y = working_tree_row_at(&mut app);
    let (second_y, _) = commit_row_at(&mut app, "second commit");
    assert!(wt_y < second_y, "working tree 行应在所有 commit 之前");
    assert!(app.commit_graph.working_tree_at(wt_y));

    // 进入 single commit 详情后点击 working tree 行：退出详情，恢复工作区。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail");
    assert!(app.source_control.detail.is_some());

    click_working_tree_row(&mut app, KeyModifiers::NONE);
    assert!(
        app.source_control.detail.is_none(),
        "working tree 回到工作区"
    );
    assert!(app.commit_graph.selected_working_tree());
    assert_eq!(app.status, "Showing working changes");
    assert_eq!(app.source_control.keys, KeyStop::Commits);

    // 工作区 COMMIT 输入框可设置提交 message（点击输入框后输入）。
    draw(&mut app, 110, 44);
    let input = app.source_control.last_input_area;
    left_click(&mut app, input.x + 2, input.y + 1);
    assert_eq!(app.source_control.keys, KeyStop::Message);
    press(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    assert_eq!(app.source_control.message, "x");
    app.source_control.clear_message();

    // 详情加载中点击 working tree 行使旧回调过期，不再弹回详情。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    assert!(app.git_view_job.is_some(), "详情开始加载");
    click_working_tree_row(&mut app, KeyModifiers::NONE);
    assert!(app.source_control.detail.is_none());
    finish_git_view(&mut app, "the cancelled commit detail");
    assert!(
        app.source_control.detail.is_none(),
        "过期 commit 详情不得弹回"
    );
    assert_eq!(app.status, "Showing working changes");
    assert!(app.commit_graph.selected_working_tree());
}

/// commit ↔ working tree 的 Ctrl/SUPER(Cmd)+点击比较：点击顺序忽略，永远
/// commit 在左、working tree 在右；选中行不变；成功后给 commit 基准色条与
/// working tree 对象色条；普通点击 working tree 清 peer 保 anchor；同一
/// working tree 行 Ctrl+点击按普通点击处理。
#[test]
fn ctrl_click_working_tree_compares_both_orders_with_working_tree_on_right() {
    use crate::widgets::source_control::CommitDetailMode;
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let first = commit_row_at(&mut app, "first commit").1;
    let second = commit_row_at(&mut app, "second commit").1;

    // 顺序 1：选中 commit 后 Ctrl+点击 working tree。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail");
    click_working_tree_row(&mut app, KeyModifiers::CONTROL);
    assert!(app.git_view_job.is_some(), "working tree 比较开始加载");
    assert_eq!(
        app.status,
        format!(
            "Loading git diff {}..working tree\u{2026}",
            second.short_hash
        )
    );
    assert_eq!(app.commit_graph.compare_anchor(), None, "成功前不写高亮");
    assert!(!app.commit_graph.compare_peer_working_tree());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    finish_git_view(&mut app, "the commit-to-working-tree compare");
    assert_eq!(
        app.status,
        format!("Showing changes {}..working tree", second.short_hash)
    );
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("进入 commit ↔ working tree 比较详情");
    assert!(matches!(
        &detail.mode,
        CommitDetailMode::WorkingTree { hash, .. } if hash == &second.hash
    ));
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert!(app.commit_graph.compare_peer_working_tree());
    assert_eq!(app.commit_graph.compare_peer(), None);

    // 普通点击 working tree：回到工作区，清对象高亮（working tree），保留基准。
    click_working_tree_row(&mut app, KeyModifiers::NONE);
    assert!(app.source_control.detail.is_none());
    assert!(app.commit_graph.selected_working_tree());
    assert!(!app.commit_graph.compare_peer_working_tree());
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );

    // 顺序 2：选中 working tree 后 Ctrl+点击 commit：仍 commit 左、working 右，
    // 选中行保持 working tree 不变。
    click_commit_row(&mut app, "first commit", KeyModifiers::CONTROL);
    assert!(app.git_view_job.is_some(), "反序 working tree 比较开始加载");
    assert_eq!(
        app.status,
        format!(
            "Loading git diff {}..working tree\u{2026}",
            first.short_hash
        )
    );
    assert!(app.commit_graph.selected_working_tree());
    finish_git_view(&mut app, "the working-tree-to-commit compare");
    assert_eq!(
        app.status,
        format!("Showing changes {}..working tree", first.short_hash)
    );
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("反序也进入 commit ↔ working tree 比较详情");
    assert!(matches!(
        &detail.mode,
        CommitDetailMode::WorkingTree { hash, .. } if hash == &first.hash
    ));
    assert!(app.commit_graph.selected_working_tree());
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(first.hash.as_str())
    );
    assert!(app.commit_graph.compare_peer_working_tree());

    // Ctrl+点击当前已选中的 working tree 行：不发比较，按普通点击回到工作区。
    click_working_tree_row(&mut app, KeyModifiers::CONTROL);
    assert!(app.source_control.detail.is_none());
    assert!(app.git_view_job.is_none(), "同一行 Ctrl+点击不发起比较");
    assert_eq!(app.status, "Showing working changes");
    assert!(app.commit_graph.selected_working_tree());

    // SUPER/Cmd 与 Ctrl 同效：先选中 commit，再 SUPER+点击 working tree。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail before super click");
    click_working_tree_row(&mut app, KeyModifiers::SUPER);
    assert!(
        app.git_view_job.is_some(),
        "SUPER+点击 working tree 发起比较"
    );
    assert_eq!(
        app.status,
        format!(
            "Loading git diff {}..working tree\u{2026}",
            second.short_hash
        )
    );
    finish_git_view(&mut app, "the super commit-to-working-tree compare");
    assert_eq!(
        app.status,
        format!("Showing changes {}..working tree", second.short_hash)
    );
    assert!(matches!(
        app.source_control.detail.as_ref().map(|d| &d.mode),
        Some(CommitDetailMode::WorkingTree { hash, .. }) if hash == &second.hash
    ));
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert!(app.commit_graph.compare_peer_working_tree());

    // 选中 working tree 后 SUPER+点击 commit：仍 commit 左、working tree 右。
    click_working_tree_row(&mut app, KeyModifiers::NONE);
    assert!(app.commit_graph.selected_working_tree());
    click_commit_row(&mut app, "first commit", KeyModifiers::SUPER);
    assert!(
        app.git_view_job.is_some(),
        "反序 SUPER+点击 commit 发起比较"
    );
    assert_eq!(
        app.status,
        format!(
            "Loading git diff {}..working tree\u{2026}",
            first.short_hash
        )
    );
    assert!(app.commit_graph.selected_working_tree());
    finish_git_view(&mut app, "the super working-tree-to-commit compare");
    assert_eq!(
        app.status,
        format!("Showing changes {}..working tree", first.short_hash)
    );
    assert!(matches!(
        app.source_control.detail.as_ref().map(|d| &d.mode),
        Some(CommitDetailMode::WorkingTree { hash, .. }) if hash == &first.hash
    ));
    assert!(app.commit_graph.selected_working_tree());
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(first.hash.as_str())
    );
    assert!(app.commit_graph.compare_peer_working_tree());
}

/// 空历史仓库（尚无 commit）时在 COMMITS 按 End：不落到不存在的 commit，
/// 保持选中固定的 working tree 行。
#[test]
fn end_key_with_empty_commit_history_picks_working_tree() {
    let tmp = tempfile::tempdir().unwrap();
    git_init_with_identity(tmp.path());
    let mut app = commit_graph_app(tmp.path());
    assert_eq!(app.commit_graph.commit_count(), 0, "空仓库没有 commit");
    assert!(!app.commit_graph.has_selection(), "空图初始没有选中行");
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    press(&mut app, KeyCode::End, KeyModifiers::NONE);
    assert!(
        app.commit_graph.selected_working_tree(),
        "空历史按 End 选中固定 working tree 行"
    );
    assert!(app.commit_graph.selected_commit().is_none());
}

/// working tree 比较加载期间移动选中行：方向键立即加载新选中提交的详情，
/// 比较版本已变，旧比较回调被丢弃且不写 commit/working tree 高亮，也不把
/// 当前详情改成比较视图。
#[test]
fn working_tree_compare_loading_selection_move_discards_result() {
    use crate::widgets::source_control::CommitDetailMode;
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let second = commit_row_at(&mut app, "second commit").1;
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail");
    click_working_tree_row(&mut app, KeyModifiers::CONTROL);
    assert!(app.git_view_job.is_some());

    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    let moved = app
        .commit_graph
        .selected_commit()
        .map(|c| (c.hash.clone(), c.short_hash.clone()))
        .expect("方向键移动后有选中行");
    assert_ne!(moved.0, second.hash);
    assert_eq!(
        app.status,
        format!("Loading commit {}\u{2026}", moved.1),
        "方向键移动选中后立即发起新提交详情加载"
    );

    finish_git_view(&mut app, "the superseded working-tree compare");
    assert!(
        matches!(
            app.source_control.detail.as_ref().map(|d| &d.mode),
            Some(CommitDetailMode::Single { hash, short })
                if hash == &moved.0 && short == &moved.1
        ),
        "旧比较回调不得覆盖方向键打开的当前单提交详情：{:?}",
        app.source_control.detail.as_ref().map(|d| &d.mode)
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(moved.0.as_str())
    );
    assert_eq!(app.commit_graph.compare_anchor(), None);
    assert!(!app.commit_graph.compare_peer_working_tree());
    assert_eq!(app.commit_graph.compare_peer(), None);
}

/// COMMITS 键盘：从最新 commit 按 Up 移到固定 working tree 行时立即像鼠标
/// 点击一样关闭 commit 详情回可编辑工作区视图；再按 Enter 仍留在工作区。
#[test]
fn keyboard_up_to_working_tree_closes_commit_detail() {
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let third = commit_row_at(&mut app, "third commit").1;
    click_commit_row(&mut app, "third commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the third commit detail");
    assert_eq!(app.status, format!("Showing commit {}", third.short_hash));

    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert!(
        app.commit_graph.selected_working_tree(),
        "Up 从最新 commit 移到 working tree 行"
    );
    assert!(
        app.source_control.detail.is_none(),
        "移到 working tree 行应立即像鼠标点击一样关闭详情，无需 Enter"
    );
    assert_eq!(app.status, "Showing working changes");
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.source_control.detail.is_none());
    assert_eq!(app.status, "Showing working changes");
    assert!(app.commit_graph.selected_working_tree());
}

/// 历史详情态关闭与保护：Esc 先退出详情回工作区（再按 Esc 才切回
/// Explorer），关闭按钮与离开 Source Control 视图也退出详情且让进行中的
/// 加载过期；详情期间禁用提交/全选/暂存快捷键，只读消息区不接受文本输入，
/// 上下/翻页/Home/End 只滚动只读消息。
#[test]
fn commit_detail_close_esc_guards_and_view_switch() {
    use crate::widgets::source_control::CommitDetailMode;
    use crossterm::event::{MouseButton, MouseEventKind};
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let first = commit_row_at(&mut app, "first commit").1;
    let second = commit_row_at(&mut app, "second commit").1;
    let third = commit_row_at(&mut app, "third commit").1;

    // 进入 second 单 commit 详情。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail");
    assert_eq!(app.source_control.keys, KeyStop::Commits);
    assert!(matches!(
        app.source_control.detail.as_ref().map(|d| &d.mode),
        Some(CommitDetailMode::Single { hash, .. }) if hash == &second.hash
    ));
    let status_before = app.status.clone();
    let draft = app.source_control.message.clone();

    // 写工作区快捷键在详情态被拦下：不提交、不全选、不暂存。
    press(&mut app, KeyCode::Enter, KeyModifiers::CONTROL);
    press(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    press(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(app.status, status_before, "详情态写快捷键不改状态");
    assert!(app.git_net_job.is_none(), "详情态 Ctrl+Enter 不提交");
    assert!(
        app.source_control.multi_selection.is_empty(),
        "详情态 Ctrl+A 不全选"
    );
    assert!(app.source_control.detail.is_some(), "写快捷键不退出详情");

    // 只读消息区：普通字符、Backspace、Enter/Shift+Enter 都不改草稿。
    app.source_control.keys = KeyStop::Message;
    for code in [
        KeyCode::Char('x'),
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Enter,
    ] {
        press(&mut app, code, KeyModifiers::NONE);
    }
    press(&mut app, KeyCode::Enter, KeyModifiers::SHIFT);
    assert_eq!(
        app.source_control.message, draft,
        "只读消息区不接受文本输入"
    );
    assert_eq!(app.status, status_before, "普通 Enter 在详情态不提交");
    assert!(app.git_net_job.is_none());

    // 只读消息滚动：长 message 下 PageDown/End 向下滚，Home 回顶，Down/Up
    // 不越界；全部滚动键都不改草稿。
    app.source_control.detail.as_mut().unwrap().messages[0].text = (1..=30)
        .map(|i| format!("detail line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    draw(&mut app, 110, 44);
    let viewport = app.source_control.last_input_area.height.saturating_sub(2) as usize;
    assert!(viewport > 0, "详情消息框已渲染");
    press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
    assert!(app.source_control.detail_message_scroll > 0);
    let after_page = app.source_control.detail_message_scroll;
    press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
    assert!(app.source_control.detail_message_scroll >= after_page);
    press(&mut app, KeyCode::Home, KeyModifiers::NONE);
    assert_eq!(app.source_control.detail_message_scroll, 0);
    press(&mut app, KeyCode::End, KeyModifiers::NONE);
    assert!(app.source_control.detail_message_scroll > 0);
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert!(app.source_control.detail_message_scroll > 0);
    assert_eq!(app.source_control.message, draft);

    // Esc 先退出详情回工作区：仍在 Source Control，工作区文件恢复。
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.source_control.detail.is_none(), "Esc 退出历史详情");
    assert_eq!(app.status, "Showing working changes");
    assert_eq!(app.sidebar_view, SidebarView::SourceControl);
    assert_eq!(app.source_control.keys, KeyStop::Message);
    // 再按 Esc 才切回 Explorer。
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(app.sidebar_view, SidebarView::Explorer);

    // 从 Explorer 回到 Source Control，再进入详情后切走视图：详情被清除，
    // 切回来不会恢复。
    app.set_sidebar_view(SidebarView::SourceControl);
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail again");
    assert!(app.source_control.detail.is_some());
    app.set_sidebar_view(SidebarView::Explorer);
    assert!(
        app.source_control.detail.is_none(),
        "离开 Source Control 清详情"
    );
    assert_eq!(
        app.status, "Showing working changes",
        "离开 Source Control 恢复工作区状态"
    );
    app.set_sidebar_view(SidebarView::SourceControl);
    assert!(app.source_control.detail.is_none(), "切回不恢复旧详情");

    // 详情加载中离开 Source Control：旧加载过期不弹回，状态恢复。
    click_commit_row(&mut app, "third commit", KeyModifiers::NONE);
    assert_eq!(
        app.status,
        format!("Loading commit {}\u{2026}", third.short_hash)
    );
    app.set_sidebar_view(SidebarView::Explorer);
    assert!(app.source_control.detail.is_none());
    assert_eq!(
        app.status, "Showing working changes",
        "详情加载中离开 Source Control 恢复工作区状态"
    );
    finish_git_view(&mut app, "the detail load superseded by leaving the view");
    assert!(
        app.source_control.detail.is_none(),
        "离开视图后旧详情加载不弹回"
    );

    // 比较加载中离开 Source Control：同样过期比较请求并恢复状态。
    app.set_sidebar_view(SidebarView::SourceControl);
    click_commit_row(&mut app, "first commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the first commit detail before compare walk-away");
    click_commit_row(&mut app, "third commit", KeyModifiers::CONTROL);
    assert_eq!(
        app.status,
        format!(
            "Loading git diff {}..{}\u{2026}",
            first.short_hash, third.short_hash
        )
    );
    app.set_sidebar_view(SidebarView::Explorer);
    assert_eq!(
        app.status, "Showing working changes",
        "比较加载中离开 Source Control 恢复工作区状态"
    );
    finish_git_view(&mut app, "the compare load superseded by leaving the view");
    assert!(
        app.source_control.detail.is_none(),
        "离开视图后旧比较加载不弹回详情"
    );

    // detail 为 None 时发起比较加载再离开视图：`Loading git diff ` 前缀
    // 分支同样恢复工作区状态并使过期比较回调不弹回。
    app.set_sidebar_view(SidebarView::SourceControl);
    assert!(app.source_control.detail.is_none());
    right_click_commit(&mut app, "first commit");
    pick_commit_menu(&mut app, None, "Select for Compare");
    let compare_first = format!("Compare with Selected ({})", first.short_hash);
    right_click_commit(&mut app, "third commit");
    pick_commit_menu(&mut app, None, &compare_first);
    assert_eq!(
        app.status,
        format!(
            "Loading git diff {}..{}\u{2026}",
            first.short_hash, third.short_hash
        )
    );
    assert!(app.source_control.detail.is_none());
    app.set_sidebar_view(SidebarView::Explorer);
    assert_eq!(
        app.status, "Showing working changes",
        "无详情时比较加载中离开 Source Control 恢复工作区状态"
    );
    finish_git_view(
        &mut app,
        "the compare load without detail superseded by leaving the view",
    );
    assert!(
        app.source_control.detail.is_none(),
        "离开视图后比较加载不弹回详情"
    );
    app.set_sidebar_view(SidebarView::SourceControl);

    // 已有详情时点击另一个 commit 发起新加载，加载中按 Esc：旧详情关闭、
    // 新请求过期，完成后不会重新弹回详情。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail before the race");
    click_commit_row(&mut app, "third commit", KeyModifiers::NONE);
    assert!(app.source_control.detail.is_some(), "加载中仍显示旧详情");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.source_control.detail.is_none());
    assert_eq!(app.sidebar_view, SidebarView::SourceControl);
    finish_git_view(&mut app, "the superseded third commit detail");
    assert!(
        app.source_control.detail.is_none(),
        "Esc 后旧加载结果不弹回"
    );
    assert_eq!(app.status, "Showing working changes");

    // 关闭按钮：渲染后点击 COMMIT 标题右侧 ✕ 退出详情。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail for close button");
    draw(&mut app, 110, 44);
    let close = app.source_control.detail_close_area;
    assert!(close.width > 0 && close.height > 0, "关闭按钮已渲染");
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        close.x,
        close.y,
    ));
    assert!(app.source_control.detail.is_none(), "点击关闭按钮退出详情");
    assert_eq!(app.status, "Showing working changes");
    assert_eq!(app.sidebar_view, SidebarView::SourceControl);

    // 详情态点击 CHANGES 文件打开 diff，加载中按 Esc：旧文件 diff 回调过期，
    // 不打开标签、不抢焦点，状态保持退出详情后的提示。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail before file diff race");
    assert!(app.source_control.detail.is_some());
    app.open_source_control_entry(0);
    assert!(app.git_view_job.is_some(), "单文件 diff 正在加载");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.source_control.detail.is_none());
    assert_eq!(app.status, "Showing working changes");
    finish_git_view(&mut app, "the superseded single-file detail diff");
    assert!(app.editor.path.is_none(), "过期文件 diff 不打开标签页");
    assert!(matches!(app.focus, Pane::Tree), "过期文件 diff 不切换焦点");
    assert_eq!(app.status, "Showing working changes");

    // 切换仓库（rebind）同样退出详情并使进行中的加载过期，状态恢复。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail before rebind");
    assert!(app.source_control.detail.is_some());
    app.rebind_source_control(p);
    assert!(app.source_control.detail.is_none(), "切换仓库清除详情");
    assert_eq!(
        app.status, "Showing working changes",
        "切换仓库恢复工作区状态"
    );
    // 详情加载中 rebind（无当前详情）：加载请求过期且状态恢复。
    app.open_commit_detail(&third.hash, &third.short_hash);
    assert_eq!(
        app.status,
        format!("Loading commit {}\u{2026}", third.short_hash)
    );
    app.rebind_source_control(p);
    assert_eq!(
        app.status, "Showing working changes",
        "详情加载中切换仓库恢复工作区状态"
    );
    finish_git_view(&mut app, "the detail load superseded by rebind");
    assert!(app.source_control.detail.is_none(), "旧详情加载不弹回");

    // Compare with Working Tree 的 `Loading git diff <short>..working tree…`
    // 属于详情加载：加载中离开 Source Control 会退出详情上下文并把状态恢复
    // 为工作区提示，过期回调不再进入详情、也不再打开旧式 git diff 标签。
    app.set_sidebar_view(SidebarView::SourceControl);
    app.open_commit_diff_against_working_tree(&first.hash, &first.short_hash);
    assert_eq!(
        app.status,
        format!(
            "Loading git diff {}..working tree\u{2026}",
            first.short_hash
        )
    );
    app.set_sidebar_view(SidebarView::Explorer);
    assert_eq!(
        app.status, "Showing working changes",
        "Compare with Working Tree 加载属于详情上下文"
    );
    finish_git_view(&mut app, "the working-tree compare load left mid-flight");
    assert!(
        app.source_control.detail.is_none(),
        "离开视图后旧 Compare with Working Tree 加载不弹回详情"
    );
    assert!(
        app.editor.path.is_none(),
        "离开视图后旧 Compare with Working Tree 加载不打开标签"
    );
    app.set_sidebar_view(SidebarView::SourceControl);
}

/// 历史详情态的折叠与调高：拖拽只读消息框下方分隔条只改详情高度，
/// 点击 COMMIT 标题 / B 键折叠展开，CHANGES 折叠时 Enter 不打开文件，
/// 展开后 Enter 打开 `<路径> @ <短 hash>` 单文件 diffview；List 焦点下
/// 屏幕阅读器读详情改动文件。
#[test]
fn commit_detail_folds_resizes_and_opens_single_file_diff() {
    use crate::git::ChangeKind;
    use crate::widgets::diff::DiffSource;
    use crossterm::event::{MouseButton, MouseEventKind};
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let second = commit_row_at(&mut app, "second commit").1;
    let parent_short = git_ok(p, &["rev-parse", "--short", &format!("{}^1", second.hash)]);
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail");
    draw(&mut app, 110, 44);

    // 拖拽只读消息框下方分隔条：高度写 detail_message_rows，不动工作区
    // message_rows；CHANGES 随之下移。
    let splitter = app.source_control.last_message_splitter;
    let input_h = app.source_control.last_input_area.height;
    let changes_y = app.source_control.last_list_area.y;
    assert_eq!(splitter.height, 1);
    assert_eq!(input_h, 1 + 2, "单行 message 的只读框默认高度");
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        splitter.x + 2,
        splitter.y,
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        splitter.x + 2,
        splitter.y + 2,
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        splitter.x + 2,
        splitter.y + 2,
    ));
    assert_eq!(app.source_control.detail_message_rows, Some(3));
    assert_eq!(
        app.source_control.message_rows, None,
        "详情拖拽不动工作区提交框"
    );
    draw(&mut app, 110, 44);
    assert_eq!(app.source_control.last_input_area.height, 5);
    assert_eq!(app.source_control.last_list_area.y, changes_y + 2);

    // 点击 COMMIT 标题折叠只读消息框；再点一次展开并聚焦只读消息区。
    let header = app.source_control.commit_header_area;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        header.x + 2,
        header.y,
    ));
    draw(&mut app, 110, 44);
    assert!(app.source_control.commit_collapsed, "点击 COMMIT 标题折叠");
    assert_eq!(app.source_control.last_input_area, Rect::default());
    assert_eq!(
        app.source_control.last_list_area.y,
        header.y + 1,
        "CHANGES 紧接折叠的 COMMIT 标题"
    );
    assert_eq!(app.source_control.last_message_splitter, Rect::default());
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        header.x + 2,
        header.y,
    ));
    assert!(!app.source_control.commit_collapsed, "再点展开");
    assert_eq!(
        app.source_control.keys,
        KeyStop::Message,
        "展开后聚焦只读消息区"
    );
    let snap = app.a11y_snapshot();
    assert_eq!(
        snap.focus,
        format!("Source Control, commit details, {}", second.short_hash)
    );
    assert_eq!(snap.item.as_deref(), Some("second commit"));

    // Message 焦点按 B 不折叠也不写入；切到 COMMITS 焦点后 B 折叠/展开。
    let draft = app.source_control.message.clone();
    press(&mut app, KeyCode::Char('b'), KeyModifiers::NONE);
    assert!(!app.source_control.commit_collapsed);
    assert_eq!(app.source_control.message, draft, "只读区不插入字母");
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE); // Message -> List
    assert_eq!(app.source_control.keys, KeyStop::List);
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE); // List -> Commits
    assert_eq!(app.source_control.keys, KeyStop::Commits);
    press(&mut app, KeyCode::Char('b'), KeyModifiers::NONE);
    assert!(app.source_control.commit_collapsed, "COMMITS 焦点按 B 折叠");
    press(&mut app, KeyCode::Char('b'), KeyModifiers::NONE);
    assert!(!app.source_control.commit_collapsed, "再按 B 展开");

    // List 焦点：屏幕阅读器读详情文件数；Left 折叠 CHANGES，折叠时 Enter
    // 不打开文件、Right 展开后 Enter 打开单文件 diffview。
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE); // Message -> List
    assert_eq!(app.source_control.keys, KeyStop::List);
    let snap = app.a11y_snapshot();
    assert_eq!(snap.focus, "Source Control, 1 changed file");
    assert_eq!(snap.item.as_deref(), Some("f.txt, modified"));
    // 屏幕阅读器按详情文件类型读出 renamed/added/deleted/modified。
    for (kind, word) in [
        (ChangeKind::CommittedRenamed, "renamed"),
        (ChangeKind::CommittedAdded, "added"),
        (ChangeKind::CommittedDeleted, "deleted"),
        (ChangeKind::CommittedModified, "modified"),
    ] {
        app.source_control.detail.as_mut().unwrap().entries[0].kind = kind;
        let snap = app.a11y_snapshot();
        let expected = format!("f.txt, {word}");
        assert_eq!(snap.item.as_deref(), Some(expected.as_str()));
    }
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert!(app.source_control.detail_changes_collapsed);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.editor.path.is_none(), "折叠时 Enter 不打开文件");
    assert!(app.git_view_job.is_none());
    press(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert!(!app.source_control.detail_changes_collapsed);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    finish_git_view(&mut app, "the single-file detail diff");
    let label = format!("f.txt @ {}", second.short_hash);
    assert_eq!(app.editor.path.as_deref(), Some(Path::new(&label)));
    assert_eq!(app.status, format!("Showing {label}"));
    assert!(matches!(app.focus, Pane::Editor));
    let diff = app.editor.diff.as_ref().expect("单文件 diffview 打开");
    assert!(
        diff.right_lines.iter().any(|l| l == "two"),
        "{:?}",
        diff.right_lines
    );
    let expected_left = format!("f.txt @ {parent_short}");
    let expected_right = format!("f.txt @ {}", second.short_hash);
    assert_eq!(diff.left_title.as_deref(), Some(expected_left.as_str()));
    assert_eq!(diff.right_title.as_deref(), Some(expected_right.as_str()));
    assert_eq!(diff.source, DiffSource::Static);
    assert!(
        app.source_control.detail.is_some(),
        "打开文件 diff 后详情仍在"
    );

    // 鼠标点击 CHANGES 文件行走 `open_source_control_entry` 的详情分支，
    // 打开同一 `<路径> @ <短 hash>` 标签并复用已有标签页。
    draw(&mut app, 110, 44);
    let list = app.source_control.last_list_area;
    let tabs = app.editor.tab_count();
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        list.x + 5,
        list.y + 1,
    ));
    finish_git_view(&mut app, "the mouse-opened single-file detail diff");
    assert_eq!(app.editor.tab_count(), tabs, "同文件 diff 复用标签页");
    assert_eq!(app.editor.path.as_deref(), Some(Path::new(&label)));
    assert_eq!(app.status, format!("Showing {label}"));
    assert!(matches!(app.focus, Pane::Editor));
}

/// Compare with Working Tree 详情点击“左侧有、右侧没有”的已删除文件：打开
/// 右侧 0 字节的 WorkingCompare diff，Revert hunk 在 working tree 中递归
/// 创建缺失的父目录与文件并写回左侧内容。
#[test]
fn compare_with_working_tree_deleted_file_revert_creates_missing_dirs() {
    use crate::git::ChangeKind;
    use crate::widgets::diff::DiffSource;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let gone = p.join("nested/dir/gone.txt");
    std::fs::create_dir_all(gone.parent().unwrap()).unwrap();
    std::fs::write(&gone, "keep\nme\n").unwrap();
    assert!(git_succeeds(p, &["add", "."]));
    assert!(git_succeeds(p, &["commit", "-qm", "deleted file commit"]));
    let short = git_stdout(p, &["rev-parse", "--short", "HEAD"]);
    std::fs::remove_dir_all(p.join("nested")).unwrap();
    let mut app = commit_graph_app(p);

    right_click_commit(&mut app, "deleted file commit");
    pick_commit_menu(&mut app, None, "Compare with Working Tree");
    finish_git_view(&mut app, "the working-tree deleted-file detail");
    assert_eq!(app.status, format!("Showing changes {short}..working tree"));
    let idx = app
        .source_control
        .detail
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|e| e.path == "nested/dir/gone.txt")
        .expect("CHANGES 列出被删除文件");
    assert_eq!(
        app.source_control.detail.as_ref().unwrap().entries[idx].kind,
        ChangeKind::CommittedDeleted
    );
    app.open_source_control_entry(idx);
    finish_git_view(&mut app, "the working-tree deleted-file diff");
    let label = format!("nested/dir/gone.txt @ {short}..working tree");
    assert_eq!(app.editor.path, Some(p.join("nested/dir/gone.txt")));
    assert_eq!(app.status, format!("Showing {label}"));
    assert!(!p.join("nested").exists(), "前置：working 目录缺失");
    let diff = app.editor.diff.as_ref().unwrap();
    assert_eq!(diff.left_lines, ["keep", "me"]);
    assert!(
        diff.right_lines.is_empty(),
        "缺失的 working 文件按 0 字节处理"
    );
    assert_eq!(
        diff.left_title.as_deref(),
        Some(format!("gone.txt @ {short}").as_str())
    );
    assert_eq!(diff.right_title.as_deref(), Some("gone.txt @ working tree"));
    assert!(matches!(diff.source, DiffSource::WorkingCompare { .. }));
    assert_eq!(diff.right_path, p.join("nested/dir/gone.txt"));

    let row = diff.first_change_row().expect("删除文件有变化 hunk");
    app.revert_hunk_at_row(row);
    assert!(
        gone.exists(),
        "Revert hunk 应在 working tree 创建缺失文件与子目录"
    );
    assert_eq!(std::fs::read_to_string(&gone).unwrap(), "keep\nme\n");
    assert_eq!(app.status, "Reverted hunk in gone.txt");
    let diff = app.editor.diff.as_ref().unwrap();
    assert_eq!(diff.right_lines, ["keep", "me"]);
    assert!(diff.first_change_row().is_none(), "写回后两侧一致");
}

/// Compare with Working Tree 详情点击 working 新增文件与非 UTF-8 二进制文件：
/// 新增文件左栏按 0 字节打开；无法解码为文本时退回 git 原始单文件 patch，
/// 仍能打开并保留 `file @ short` / `file @ working tree` 标题与比较来源。
#[test]
fn compare_with_working_tree_added_and_binary_file_diffs() {
    use crate::git::ChangeKind;
    use crate::widgets::diff::DiffSource;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    std::fs::write(p.join("seed.txt"), "seed\n").unwrap();
    assert!(git_succeeds(p, &["add", "."]) && git_succeeds(p, &["commit", "-qm", "base commit"]));
    std::fs::write(p.join("bin.dat"), [0xff, 0, b'a']).unwrap();
    assert!(
        git_succeeds(p, &["add", "bin.dat"]) && git_succeeds(p, &["commit", "-qm", "add binary"])
    );
    let short = git_stdout(p, &["rev-parse", "--short", "HEAD"]);
    // working tree：新增已暂存文件 added.txt，修改二进制 bin.dat。
    std::fs::write(p.join("added.txt"), "new\n").unwrap();
    assert!(git_succeeds(p, &["add", "added.txt"]));
    std::fs::write(p.join("bin.dat"), [0xff, 0, b'b']).unwrap();

    let mut app = commit_graph_app(p);
    right_click_commit(&mut app, "add binary");
    pick_commit_menu(&mut app, None, "Compare with Working Tree");
    finish_git_view(&mut app, "the working-tree added/binary detail");
    assert_eq!(app.status, format!("Showing changes {short}..working tree"));
    let detail = app.source_control.detail.as_ref().unwrap();
    let added = detail
        .entries
        .iter()
        .position(|e| e.path == "added.txt")
        .expect("CHANGES 含 added.txt");
    assert_eq!(detail.entries[added].kind, ChangeKind::CommittedAdded);

    // 新增文件：左栏 commit 中不存在该路径 -> 0 字节；右栏是 working 文件。
    app.open_source_control_entry(added);
    finish_git_view(&mut app, "the working-tree added-file diff");
    let added_label = format!("added.txt @ {short}..working tree");
    assert_eq!(app.status, format!("Showing {added_label}"));
    let diff = app.editor.diff.as_ref().unwrap();
    assert!(
        diff.left_lines.is_empty(),
        "commit 中没有新增路径 -> 0 字节"
    );
    assert_eq!(diff.right_lines, ["new"]);
    assert_eq!(
        diff.left_title.as_deref(),
        Some(format!("added.txt @ {short}").as_str())
    );
    assert_eq!(
        diff.right_title.as_deref(),
        Some("added.txt @ working tree")
    );
    assert!(matches!(diff.source, DiffSource::WorkingCompare { .. }));

    // 二进制文件无法按 UTF-8 解码：退回 git 原始单文件 patch（Static），
    // 仍设置 working 比较来源与左右标题。
    let binary = app
        .source_control
        .detail
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|e| e.path == "bin.dat")
        .expect("CHANGES 含 bin.dat");
    app.open_source_control_entry(binary);
    finish_git_view(&mut app, "the working-tree binary-file diff");
    let bin_label = format!("bin.dat @ {short}..working tree");
    assert_eq!(app.status, format!("Showing {bin_label}"));
    let diff = app.editor.diff.as_ref().unwrap();
    assert_eq!(diff.source, DiffSource::Static);
    assert_eq!(
        diff.left_title.as_deref(),
        Some(format!("bin.dat @ {short}").as_str())
    );
    assert_eq!(diff.right_title.as_deref(), Some("bin.dat @ working tree"));
    let pair = diff
        .working_compare
        .as_ref()
        .expect("二进制回退仍带比较来源");
    assert_eq!(pair.right.label, PathBuf::from("bin.dat @ working tree"));
    assert_eq!(
        pair.right.source,
        crate::widgets::diff::DiffSideSource::File(p.join("bin.dat"))
    );
    assert!(diff.shows_working_compare_buttons());
}

/// 与工作区无差异时仍进入比较详情（CHANGES 为空、不打开整份 diff 标签）；
/// 无效 revision 在状态栏报错，不替换当前标签页。
#[test]
fn commit_compare_empty_and_error_paths() {
    use crate::widgets::source_control::CommitDetailMode;
    let tmp = make_committed_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let head = commit_row_at(&mut app, "init").1;

    right_click_commit(&mut app, "init");
    pick_commit_menu(&mut app, None, "Compare with Working Tree");
    finish_git_view(&mut app, "the clean working-tree compare");
    assert_eq!(
        app.status,
        format!("Showing changes {}..working tree", head.short_hash)
    );
    assert!(
        app.editor.path.is_none(),
        "与工作区无差异也不打开整份 diff 标签"
    );
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("与工作区无差异仍进入详情");
    assert!(matches!(
        &detail.mode,
        CommitDetailMode::WorkingTree { hash, .. } if hash == &head.hash
    ));
    assert!(
        detail.entries.is_empty(),
        "无差异时 CHANGES 为空：{:?}",
        detail.entries
    );
    assert_eq!(detail.messages.len(), 1);
    assert_eq!(detail.messages[0].text, "init");
    assert!(app.commit_graph.compare_anchor().is_none());
    assert!(app.commit_graph.compare_peer().is_none());

    let kept = app.editor.path.clone();
    app.source_control.clear_detail();
    app.open_commit_diff_against_working_tree(
        "0000000000000000000000000000000000000000",
        "0000000",
    );
    finish_git_view(&mut app, "the failed working-tree compare");
    assert!(app.status.starts_with("Compare failed:"), "{}", app.status);
    assert!(app.source_control.detail.is_none(), "失败的比较不进入详情");
    assert_eq!(app.editor.path, kept, "失败的比较不替换当前标签页");

    // Ctrl+点击路径的 commit ↔ working tree 比较失败：同样不写高亮。
    app.commit_graph.clear_compare();
    app.compare_commit_with_working_tree("0000000000000000000000000000000000000000", "0000000");
    finish_git_view(&mut app, "the failed ctrl-click working-tree compare");
    assert!(app.status.starts_with("Compare failed:"), "{}", app.status);
    assert!(app.source_control.detail.is_none(), "失败的比较不进入详情");
    assert_eq!(app.editor.path, kept, "失败的比较不替换当前标签页");
    assert_eq!(app.commit_graph.compare_anchor(), None, "失败不写基准");
    assert!(
        !app.commit_graph.compare_peer_working_tree(),
        "失败不写对象"
    );
    assert_eq!(app.commit_graph.compare_peer(), None);

    app.commit_graph.set_compare_anchor(&head.hash);
    app.open_commit_diff_between(
        "0000000000000000000000000000000000000000",
        "0000000",
        &head.hash,
        &head.short_hash,
    );
    finish_git_view(&mut app, "the failed between-commits compare");
    assert!(app.status.starts_with("Compare failed:"), "{}", app.status);
    assert_eq!(app.editor.path, kept, "失败的比较不替换当前标签页");
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(head.hash.as_str()),
        "失败不修改比较基准"
    );
    assert_eq!(app.commit_graph.compare_peer(), None, "失败不设置比较对象");

    // 单 commit 详情读取失败：状态栏报 Show commit failed，不进入详情、
    // 不替换当前标签页。
    app.open_commit_detail("0000000000000000000000000000000000000000", "0000000");
    finish_git_view(&mut app, "the failed commit detail");
    assert!(
        app.status.starts_with("Show commit failed:"),
        "{}",
        app.status
    );
    assert!(
        app.source_control.detail.is_none(),
        "失败的详情加载不进入详情"
    );
    assert_eq!(app.editor.path, kept, "失败的详情加载不替换当前标签页");
}

/// 比较请求尚未落地时被后续 git view 请求取代：旧回调被丢弃，不打开标签页，
/// 也不改变既有基准/对象高亮。
#[test]
fn commit_compare_superseded_request_keeps_highlight() {
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let first = commit_row_at(&mut app, "first commit").1;
    let second = commit_row_at(&mut app, "second commit").1;
    app.commit_graph.set_compare_anchor(&second.hash);
    let kept = app.editor.path.clone();

    app.open_commit_diff_between(
        &first.hash,
        &first.short_hash,
        &second.hash,
        &second.short_hash,
    );
    // 用一个立即完成的占位 git view 取代尚未落地的比较请求。
    app.spawn_git_view(|| Box::new(|_app: &mut App| {}));
    finish_git_view(&mut app, "the superseding git view");
    assert!(!app.drain_git_view(), "被取代的旧比较回调不会再被应用");

    assert_eq!(app.editor.path, kept, "被取代的比较不打开标签页");
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str()),
        "被取代时保留旧基准"
    );
    assert_eq!(
        app.commit_graph.compare_peer(),
        None,
        "被取代时不设置比较对象"
    );
}

/// 比较加载期间用方向键移动选中行：方向键立即打开新选中提交的单提交详情，
/// 旧比较回调被丢弃，不进入比较详情，也不写回比较高亮或覆盖新选中行。
#[test]
fn commit_compare_loading_selection_move_keeps_new_selection() {
    use crate::widgets::source_control::CommitDetailMode;
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let second = commit_row_at(&mut app, "second commit").1;

    // 先选中并进入 second 详情，再 Ctrl+点击 third 发起 second..third 比较。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    let kept_tab = app.editor.path.clone();
    click_commit_row(&mut app, "third commit", KeyModifiers::CONTROL);
    assert_eq!(app.commit_graph.compare_anchor(), None);
    assert_eq!(app.commit_graph.compare_peer(), None);

    // 加载中通过真实键盘路由按下方向键移动选中行：立即像鼠标点击一样加载
    // 新选中提交的详情（使旧比较请求过期）。
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    let moved = app
        .commit_graph
        .selected_commit()
        .map(|c| (c.hash.clone(), c.short_hash.clone()))
        .expect("方向键移动后有选中行");
    assert_ne!(moved.0, second.hash, "方向键应把选中行移离发起比较时的行");
    assert_eq!(
        app.status,
        format!("Loading commit {}\u{2026}", moved.1),
        "方向键移动后立即加载新选中提交详情"
    );
    assert_eq!(app.commit_graph.compare_anchor(), None);
    assert_eq!(app.commit_graph.compare_peer(), None);

    finish_git_view(&mut app, "the superseded between-commits detail");
    assert_eq!(app.editor.path, kept_tab, "旧比较回调不打开标签页");
    assert!(
        matches!(
            app.source_control.detail.as_ref().map(|d| &d.mode),
            Some(CommitDetailMode::Single { hash, short })
                if hash == &moved.0 && short == &moved.1
        ),
        "旧比较回调不改写方向键打开的当前详情：{:?}",
        app.source_control.detail.as_ref().map(|d| &d.mode)
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(moved.0.as_str()),
        "旧比较回调不覆盖键盘移动后的选中行"
    );
    assert_eq!(
        app.commit_graph.compare_anchor(),
        None,
        "旧比较回调不写入 anchor"
    );
    assert_eq!(
        app.commit_graph.compare_peer(),
        None,
        "旧比较回调不写入 peer"
    );
}

/// 比较加载期间用右键菜单改选基准（包括取消后重新选择与发起时相同的基准）：
/// 旧比较回调被丢弃，不进入比较详情，也不覆盖新基准或写回 peer。
#[test]
fn commit_compare_loading_select_for_compare_keeps_new_anchor() {
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let first = commit_row_at(&mut app, "first commit").1;
    let second = commit_row_at(&mut app, "second commit").1;

    // 基准 first，通过 Compare with Selected 发起 first..third 比较。
    right_click_commit(&mut app, "first commit");
    pick_commit_menu(&mut app, None, "Select for Compare");
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(first.hash.as_str())
    );
    let cs_first = format!("Compare with Selected ({})", first.short_hash);
    right_click_commit(&mut app, "third commit");
    pick_commit_menu(&mut app, None, &cs_first);
    assert_eq!(app.commit_graph.compare_peer(), None, "加载中尚未写 peer");

    // 加载中改选 second 为比较基准：新基准 + 清空 peer。
    right_click_commit(&mut app, "second commit");
    pick_commit_menu(&mut app, None, "Select for Compare");
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(app.commit_graph.compare_peer(), None);

    finish_git_view(&mut app, "the loading first..third compare detail");
    assert!(
        app.source_control.detail.is_none(),
        "旧比较回调不写入过期的比较详情"
    );
    assert!(app.editor.path.is_none(), "旧比较回调不打开标签页");
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str()),
        "旧比较回调不覆盖新的比较基准"
    );
    assert_eq!(
        app.commit_graph.compare_peer(),
        None,
        "旧比较回调不重新写回 peer"
    );

    // 发起 second..third 比较后，加载中先 Unselect 再重新 Select for Compare
    // second：基准 hash 与发起时相同，但版本已变，旧 Compare with Selected
    // 完成后被丢弃，不得再次覆盖 anchor 或写回 peer=third。
    let cs_second = format!("Compare with Selected ({})", second.short_hash);
    right_click_commit(&mut app, "third commit");
    pick_commit_menu(&mut app, None, &cs_second);
    right_click_commit(&mut app, "second commit");
    pick_commit_menu(&mut app, None, "Unselect for Compare");
    assert_eq!(app.commit_graph.compare_anchor(), None);
    assert_eq!(app.commit_graph.compare_peer(), None);
    right_click_commit(&mut app, "second commit");
    pick_commit_menu(&mut app, None, "Select for Compare");
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    finish_git_view(&mut app, "the loading second..third compare detail");
    assert!(
        app.source_control.detail.is_none(),
        "重选同一基准后旧 Compare with Selected 不得写入详情"
    );
    assert!(
        app.editor.path.is_none(),
        "旧 Compare with Selected 不打开标签页"
    );
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str()),
        "重选同一基准后旧 Compare with Selected 不得覆盖新选择"
    );
    assert_eq!(
        app.commit_graph.compare_peer(),
        None,
        "旧 Compare with Selected 回调不写回 peer"
    );
}

/// #1353: clicking a conflicted entry opens the merge editor on git stages,
/// Reopen as Text switches to the marker flow, Complete Merge refuses while
/// conflicts remain, and Accept All Incoming + Complete Merge stages it.
#[test]
fn merge_editor_opens_stages_reopens_as_text_accepts_incoming_and_completes() {
    let tmp = tempfile::tempdir().unwrap();
    conflicted_repo(tmp.path());
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let idx = wait_for_conflicted_entry(&mut app);
    app.open_source_control_entry(idx);
    assert_eq!(
        app.editor.path.as_deref().map(|p| p.file_name().unwrap()),
        Some(std::ffi::OsStr::new("shared.txt")),
        "the conflicted file must open"
    );
    let mv = app.editor.merge.as_ref().expect("the merge editor is up");
    assert!(!mv.from_markers, "git stages, not marker synthesis");
    assert_eq!(mv.conflicts.len(), 2, "both overlapping hunks tracked");
    assert_eq!(mv.base[1], "base-one");
    assert_eq!(mv.conflicts[0].ours, vec!["main-one".to_string()]);
    assert_eq!(mv.conflicts[0].theirs, vec!["feature-one".to_string()]);
    assert_eq!(app.editor.lines[1], "base-one");
    assert_eq!(app.editor.cursor_row, mv.conflicts[0].result_start);
    assert!(app.status.contains("2 conflicts"), "{}", app.status);

    // "Reopen as Text" reaches the unchanged in-buffer marker flow.
    app.run_command(crate::widgets::command_palette::Command::ReopenAsText);
    assert!(app.editor.merge.is_none(), "back to a plain text tab");
    assert_eq!(app.editor.conflicts().len(), 2);

    // Reopen merge editor, verify refusal while unresolved, then accept & complete.
    app.open_source_control_entry(idx);
    app.complete_merge();
    assert!(app.status.contains("unresolved"), "{}", app.status);
    let screen = draw_screen(&mut app, 140, 40);
    assert!(screen.contains("MERGE (git stages)"), "{screen}");
    assert!(
        screen.contains("\"Merge: Complete Merge\" stages the file"),
        "{screen}"
    );
    app.run_command(crate::widgets::command_palette::Command::MergeAcceptAllIncoming);
    assert_eq!(
        app.editor
            .merge
            .as_ref()
            .map(|mv| mv.unresolved_count())
            .unwrap_or(usize::MAX),
        0
    );
    assert_eq!(
        app.editor.lines.join("\n"),
        "alpha\nfeature-one\nm1\nm2\nm3\nm4\nm5\nfeature-two\nomega"
    );

    app.complete_merge();
    assert!(
        app.status.contains("Merge complete: staged shared.txt"),
        "{}",
        app.status
    );
    let disk = std::fs::read_to_string(tmp.path().join("shared.txt")).unwrap();
    assert!(!disk.contains("<<<<<<<"));
    let out = git_stdout_untrimmed(tmp.path(), &["status", "--porcelain"]);
    let line = out
        .lines()
        .find(|l| l.contains("shared.txt"))
        .expect("shared.txt still in status");
    assert!(line.starts_with("M "), "expected M , was {line:?}");
}

/// #989: while merge conflicts remain unresolved with conflict markers on
/// disk, Stage, Stage All, Commit, and Commit All all refuse and keep the
/// file unmerged; once resolved by hand, Stage All succeeds.
#[test]
fn unresolved_merge_conflicts_refuse_staging_commit_and_commit_all() {
    let tmp = tempfile::tempdir().unwrap();
    conflicted_repo(tmp.path());
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let idx = wait_for_conflicted_entry(&mut app);

    app.stage_source_control_entry(idx);
    assert!(
        app.status
            .contains("shared.txt still has conflict markers: resolve it before staging"),
        "{}",
        app.status
    );
    app.stage_all_source_control();
    assert!(
        app.status.contains("shared.txt still has conflict markers"),
        "{}",
        app.status
    );
    assert_eq!(
        crate::git::unmerged_paths(tmp.path()),
        vec![String::from("shared.txt")]
    );

    app.source_control.message = String::from("Merge feature");
    app.commit_source_control();
    wait_for_git_net(&mut app);
    assert!(
        !git_stdout_untrimmed(tmp.path(), &["show", "HEAD:shared.txt"]).contains("<<<<<<<"),
        "the conflict markers were committed"
    );
    let feedback = app
        .source_control
        .commit_feedback
        .clone()
        .unwrap_or_default();
    assert!(feedback.contains("Resolve 1 merge conflict"), "{feedback}");
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.source_control.message, "Merge feature",
        "the message is kept"
    );

    app.commit_all_source_control();
    assert!(!git_stdout_untrimmed(tmp.path(), &["show", "HEAD:shared.txt"]).contains("<<<<<<<"));
    assert_eq!(
        crate::git::unmerged_paths(tmp.path()),
        vec![String::from("shared.txt")],
        "nothing was staged"
    );
    assert!(
        app.status.contains("Resolve 1 merge conflict"),
        "{}",
        app.status
    );

    std::fs::write(
        tmp.path().join("shared.txt"),
        "alpha\nfeature-one\nm1\nm2\nm3\nm4\nm5\nfeature-two\nomega\n",
    )
    .unwrap();
    app.stage_all_source_control();
    assert!(app.status.starts_with("Staged all"), "{}", app.status);
    assert!(crate::git::unmerged_paths(tmp.path()).is_empty());
}

/// #906: opening a partly resolved or fully hand-resolved unmerged file in
/// the merge editor preserves the user's edits and conflict states, and
/// Complete Merge stages the hand-resolved result cleanly.
#[test]
fn hand_and_partly_resolved_conflicts_preserve_edits_in_merge_editor() {
    use crate::merge_editor::ConflictState;
    let tmp = tempfile::tempdir().unwrap();
    conflicted_repo(tmp.path());
    let file = tmp.path().join("shared.txt");
    let lines: Vec<String> = std::fs::read_to_string(&file)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    let block = crate::merge::find_conflicts(&lines)[0];
    let mut edited = lines[..block.ours_start].to_vec();
    edited.extend(["feature-one".to_string(), "# reviewed".to_string()]);
    edited.extend_from_slice(&lines[block.theirs_end + 1..]);
    std::fs::write(&file, edited.join("\n") + "\n").unwrap();

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let idx = wait_for_conflicted_entry(&mut app);
    app.open_source_control_entry(idx);
    let mv = app.editor.merge.as_ref().expect("the merge editor is up");
    assert_eq!(mv.conflicts.len(), 1, "only the marked block is left");
    assert_eq!(mv.conflicts[0].ours, ["main-two"]);
    assert_eq!(
        app.editor.lines[..3],
        ["alpha", "feature-one", "# reviewed"]
    );

    // Fully hand-resolved file keeps its Result, infers Manual/Incoming, and completes.
    let resolved = "alpha\nboth-one\nm1\nm2\nm3\nm4\nm5\nfeature-two\nomega\n";
    std::fs::write(&file, resolved).unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let idx = wait_for_conflicted_entry(&mut app);
    app.open_source_control_entry(idx);
    let mv = app.editor.merge.as_ref().expect("the merge editor is up");
    let states: Vec<_> = mv.conflicts.iter().map(|c| c.state).collect();
    assert_eq!(states, [ConflictState::Manual, ConflictState::Incoming]);
    assert_eq!(app.editor.lines.join("\n") + "\n", resolved);
    assert!(!app.editor.dirty, "nothing in the file was replaced");
    app.complete_merge();
    assert!(app.status.contains("staged shared.txt"), "{}", app.status);
    assert_eq!(
        git_stdout_untrimmed(tmp.path(), &["show", ":shared.txt"]),
        resolved
    );
}

#[test]
fn keeping_the_modified_side_of_a_modify_delete_stages_it() {
    // Negative: the side that kept the file still wins as before.
    let tmp = tempfile::tempdir().unwrap();
    let mut app = open_modify_delete(tmp.path(), true);
    app.run_command(crate::widgets::command_palette::Command::MergeAcceptAllCurrent);
    app.complete_merge();
    assert_eq!(
        git_stdout_untrimmed(tmp.path(), &["show", ":gone.txt"]),
        "x\ny-main\n"
    );
    assert_eq!(
        git_stdout_untrimmed(tmp.path(), &["ls-files", "-u", "gone.txt"]),
        ""
    );
    assert!(tmp.path().join("gone.txt").exists());
}

/// #1113: a rename reaches the on-disk file even while its Source Control diff
/// tab is open, and reopening that diff still reuses the existing diff tab.
#[test]
fn rename_reaches_file_with_open_scm_diff_and_reopen_reuses_tab() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let main = tmp.path().join("main.ts");
    std::fs::write(&main, "greet(1);\ngreet(2);\n// todo\n").unwrap();
    for _ in 0..2 {
        app.editor
            .open_head_diff_with_text(
                PathBuf::from("main.ts (HEAD)"),
                "greet(1);\ngreet(2);\n",
                &main,
                true,
            )
            .unwrap();
    }
    assert_eq!(
        app.editor
            .editors
            .iter()
            .filter(|e| e.diff.is_some())
            .count(),
        1
    );

    let (files, occurrences) = app.apply_rename_edits(&greet_to_welcome(&main)).unwrap();
    assert_eq!((files, occurrences), (1, 2));
    assert_eq!(
        std::fs::read_to_string(&main).unwrap(),
        "welcome(1);\nwelcome(2);\n// todo\n"
    );
}

/// #371: the scrubber's keys move through history, and anything else keeps
/// its normal meaning.
///
/// The consumed/not-consumed split is the point. A scrubber that swallowed
/// every key would be a mode, and the user would lose their editor to a
/// gesture they meant as a glance.
#[test]
fn the_scrubber_consumes_its_own_keys_and_no_others() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let fake = |h: &str, sum: &str| crate::git::GraphCommit {
        hash: String::from(h),
        short_hash: String::from(&h[..7]),
        parents: Vec::new(),
        refs: Vec::new(),
        summary: String::from(sum),
        author: String::from("t"),
        timestamp: crate::git::current_unix_seconds(),
        age_secs: 0,
    };
    app.scrub.scrubber = Some(crate::scrubber::Scrubber::new(vec![
        fake("aaaaaaa1", "newest"),
        fake("bbbbbbb2", "older"),
    ]));

    // Left steps back and lands on HEAD, not past it.
    assert!(app.handle_scrubber_key(KeyCode::Left));
    assert_eq!(
        app.scrub.scrubber.as_ref().unwrap().position(),
        crate::scrubber::Position::At(0)
    );
    assert!(app.status.contains("aaaaaaa"), "status: {}", app.status);
    assert!(
        app.status.contains("newest"),
        "the summary helps: {}",
        app.status
    );

    // Home returns to the working tree from anywhere.
    assert!(app.handle_scrubber_key(KeyCode::Left));
    assert!(app.handle_scrubber_key(KeyCode::Home));
    assert_eq!(
        app.scrub.scrubber.as_ref().unwrap().position(),
        crate::scrubber::Position::Working
    );

    // A key the scrubber does not use is NOT consumed, so it still means
    // whatever it meant before.
    assert!(
        !app.handle_scrubber_key(KeyCode::Char('x')),
        "an unrelated key must pass through"
    );
    assert!(
        app.scrub.scrubber.is_some(),
        "and must not close the scrubber"
    );

    // Esc closes, and the live buffer is simply what is there — the
    // scrubber never replaced it, so closing cannot lose unsaved work.
    assert!(app.handle_scrubber_key(KeyCode::Esc));
    assert!(app.scrub.scrubber.is_none());
    // With no scrubber open, its keys are not consumed either.
    assert!(!app.handle_scrubber_key(KeyCode::Left));
}

#[test]
fn a_staged_view_reruns_when_a_status_refresh_lands_unchanged() {
    // Replacing an already-staged file's bytes leaves porcelain status
    // identical ("M  seed.txt" before and after), so a "status changed"
    // gate would never re-run the staged view. The completed refresh is the
    // signal, and it flows through the real worker drain here.
    let (tmp, f) = repo_with_seed("alpha\n");
    let root = tmp.path().to_path_buf();
    let mut app = App::new(root.clone()).unwrap();
    // Let the worker's first status land so later ones can compare equal.
    crate::test_budget::await_spawned(
        crate::test_budget::tests::RESTORED_SHELL_BASE,
        "the git worker's first status",
        || {
            app.try_install_pending_init();
            app.git.status().in_repo
        },
    );
    std::fs::write(&f, "alpha\nbeta\n").unwrap();
    git_ok(&root, &["add", "seed.txt"]);
    let raw = crate::git::diff_staged(&root).unwrap();
    app.editor
        .open_git_diff_side_by_side(std::path::Path::new("git diff --staged"), &raw)
        .unwrap();
    app.tag_open_diff(crate::widgets::diff::DiffSource::GitCommand {
        root: root.clone(),
        kind: crate::widgets::diff::GitDiffKind::Staged,
    });
    assert!(
        app.editor
            .diff
            .as_ref()
            .unwrap()
            .right_lines
            .iter()
            .any(|l| l == "beta")
    );

    // Same porcelain status, different index bytes.
    std::fs::write(&f, "alpha\ngamma\n").unwrap();
    git_ok(&root, &["add", "seed.txt"]);
    app.active_git_bypass_debounce();
    app.refresh_git_status_debounced();
    crate::test_budget::await_spawned(
        crate::test_budget::tests::RESTORED_SHELL_BASE,
        "the staged view to show the re-staged bytes",
        || {
            app.try_install_pending_init();
            app.editor
                .diff
                .as_ref()
                .is_some_and(|d| d.right_lines.iter().any(|l| l == "gamma"))
        },
    );
}

#[test]
fn a_rebuild_that_changes_the_rows_drops_the_hunk_anchor() {
    // `nav_anchor` is the one input to `action_row`, which S/U/R read. Over
    // rebuilt rows the remembered index names whatever now sits there, so
    // the anchor is dropped and the actions fall back to the viewport, as
    // after a manual scroll.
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
    app.jump_diff_change(true);
    assert!(
        app.editor.diff.as_ref().unwrap().nav_anchor.is_some(),
        "precondition: a jump anchored a hunk"
    );
    // A new hunk ABOVE the anchored one shifts every row under the index.
    rewrite_later(&f, "A\nB\nc\nd\nE\n");
    assert!(app.refresh_open_diff_views(false, &[], &no_paths()));
    assert_eq!(
        app.editor.diff.as_ref().unwrap().nav_anchor,
        None,
        "the anchor does not survive rows it no longer describes"
    );
}

/// A staged pipe a LIVE croft holds survives the sweep at any age (#362),
/// while pipes from exited holders and unclaimed staged files age out and
/// files croft did not stage are never deleted.
#[test]
fn the_staging_sweep_spares_a_pipe_a_live_croft_still_holds() {
    let tmp = tempfile::tempdir().unwrap();
    let staged = tmp.path().join("view-stdin");
    std::fs::create_dir_all(&staged).unwrap();

    // A live pid that is NOT this process, so `holder == process::id()` in
    // production cannot be what spares it and the liveness probe has to run.
    let mut peer = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let live = peer.id();
    let dead = {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    };

    let held_live = staged.join(format!("held-{live}-stdin-999999-0.csv"));
    let held_dead = staged.join(format!("held-{dead}-stdin-999999-1.csv"));
    let unclaimed = staged.join("stdin-999999-2.csv");
    let stranger = staged.join("notes.txt");
    for p in [&held_live, &held_dead, &unclaimed, &stranger] {
        std::fs::write(p, b"a,b\n1,2\n").unwrap();
    }
    let old = std::time::SystemTime::now() - (STAGED_STDIN_RETENTION * 2);
    for p in [&held_live, &held_dead, &unclaimed, &stranger] {
        let f = std::fs::File::options().write(true).open(p).unwrap();
        f.set_times(std::fs::FileTimes::new().set_modified(old))
            .unwrap();
    }

    crate::app::sweep_dead_view_sockets(tmp.path());
    let live_survived = held_live.exists();
    let _ = peer.kill();
    let _ = peer.wait();

    assert!(
        live_survived,
        "a pipe held by a running croft must survive the sweep at any age"
    );
    assert!(
        !held_dead.exists(),
        "a pipe whose holder has exited, and which has aged out, is litter"
    );
    assert!(
        !unclaimed.exists(),
        "an unclaimed staged file still ages out"
    );
    assert!(
        stranger.exists(),
        "a file croft did not stage is not croft's to delete"
    );

    // Direct sweep_staged_stdin preserves non-staged files while removing ours.
    let ours = staged.join("stdin-999999-0.txt");
    std::fs::write(&ours, b"croft's").unwrap();
    let f = std::fs::File::options().write(true).open(&ours).unwrap();
    f.set_times(std::fs::FileTimes::new().set_modified(old))
        .unwrap();
    crate::app::sweep_staged_stdin(tmp.path());
    assert!(stranger.exists(), "stranger survives direct sweep");
    assert!(!ours.exists(), "aged staged file is swept");
}

// ---- Interactive rebase in croft (#620) ----

const REBASE_PLAN: &str = "pick aaa111 c2\npick bbb222 c3\npick ccc333 c4\n\n# Rebase 805d070..ccc333 onto 805d070 (3 commands)\n#\n";

/// #620: interactive rebase todo keys rewrite actions, advance past comments
/// and blanks, refuse squash/fixup on the first non-dropped commit, stay
/// within the commit block on extra presses, ignore blank lines, and type
/// normally on comment lines.
#[test]
fn rebase_todo_action_keys_navigation_and_first_commit_guards() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app_with_open_file(tmp.path(), "git-rebase-todo", REBASE_PLAN);

    // First commit refuses squash and fixup, but accepts other actions.
    type_keys(&mut app, "s");
    assert_eq!(app.editor.lines[0], "pick aaa111 c2");
    assert_eq!(app.editor.cursor_row, 0);
    assert!(
        app.status.contains("Can't squash the first commit"),
        "{}",
        app.status
    );
    type_keys(&mut app, "f");
    assert_eq!(app.editor.lines[0], "pick aaa111 c2");
    assert!(app.status.contains("Can't fixup"), "{}", app.status);
    type_keys(&mut app, "e");
    assert_eq!(app.editor.lines[0], "edit aaa111 c2");
    assert_eq!(app.editor.cursor_row, 1);
    assert_eq!(app.status, crate::rebase_todo::HINT);

    // Extra action keys clamp on the last commit; blank lines ignore actions.
    type_keys(&mut app, "sss");
    assert_eq!(
        &app.editor.lines[..4],
        &["edit aaa111 c2", "squash bbb222 c3", "squash ccc333 c4", ""]
    );
    assert_eq!(app.editor.cursor_row, 2);
    app.editor.cursor_row = 3;
    type_keys(&mut app, "psd");
    assert_eq!(app.editor.lines[3], "", "the blank line stays blank");
    assert_eq!(app.editor.cursor_row, 3);

    // Squash below only dropped commits is refused too.
    let mut app = app_with_open_file(tmp.path(), "git-rebase-todo", REBASE_PLAN);
    type_keys(&mut app, "ds");
    assert_eq!(app.editor.lines[0], "drop aaa111 c2");
    assert_eq!(app.editor.lines[1], "pick bbb222 c3");
    assert!(app.status.contains("Can't squash"), "{}", app.status);

    // Caret skips comments/blanks to the next commit; comments type normally.
    let mut app = app_with_open_file(
        tmp.path(),
        "git-rebase-todo",
        "pick aaa111 c2\n# keep this one\n\npick bbb222 c3\n",
    );
    type_keys(&mut app, "r");
    assert_eq!(app.editor.lines[0], "reword aaa111 c2");
    assert_eq!(app.editor.cursor_row, 3, "past the comment and the blank");
    type_keys(&mut app, "f");
    assert_eq!(app.editor.lines[3], "fixup bbb222 c3");
    assert_eq!(app.editor.cursor_row, 3, "stays on the last commit");
    app.editor.cursor_row = 1;
    type_keys(&mut app, "d");
    assert_eq!(
        app.editor.lines[1], "d# keep this one",
        "a comment line types normally"
    );
}

/// #620: rebase todo shortcut keys type normally in ordinary files, and the
/// sequence-editor command quotes binary paths containing spaces.
#[test]
fn rebase_keys_type_normally_outside_todo_and_sequence_editor_quotes_path() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app_with_open_file(tmp.path(), "notes.txt", "pick aaa111 first\n");
    app.handle_key(key(KeyCode::Char('s'), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "spick aaa111 first");
    assert_eq!(
        crate::widgets::terminal::sequence_editor_command(std::path::Path::new(
            "/opt/my croft/croft"
        )),
        "'/opt/my croft/croft' edit --wait --sequence-editor"
    );
}

/// Wait for the history scrubber's finished view of where it stands to
/// replace the plain stand-in (#371); the builder runs on its own thread.
fn settle_scrub_view(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !matches!(app.scrub.view_key, Some((_, true))) {
        assert!(
            std::time::Instant::now() < deadline,
            "the scrubber's view was never built"
        );
        app.drain_scrub_views();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// #371: scrubbing steps across commits showing each commit's text and git
/// marks, immediately reuses cached finished views on return, renders the
/// historical view in place of the live buffer, and clears state on Home/Esc.
#[test]
fn scrubbing_steps_through_history_reuses_views_and_renders_git_marks() {
    let repo = scrub_repo();
    let mut app = App::new(repo.path().to_path_buf()).unwrap();
    app.editor.open(&repo.path().join("a.txt")).unwrap();
    app.scrub_history();

    assert!(app.handle_scrubber_key(KeyCode::Left), "to HEAD");
    settle_scrub_view(&mut app);
    let view = app.scrub.view.as_mut().expect("a historical view at HEAD");
    assert_eq!(view.lines, vec!["v1", "v2", "v3"]);
    assert_eq!(
        view.git_mark_at(2),
        Some(crate::widgets::editor::GitMark::Added { staged: false })
    );
    assert_eq!(view.git_mark_at(1), None, "unchanged in that commit");

    assert!(app.handle_scrubber_key(KeyCode::Left), "one older");
    settle_scrub_view(&mut app);
    let view = app.scrub.view.as_mut().unwrap();
    assert_eq!(view.lines, vec!["v1", "v2"]);
    assert_eq!(
        view.git_mark_at(1),
        Some(crate::widgets::editor::GitMark::Added { staged: false })
    );

    // Stepping back to HEAD reuses its finished view immediately.
    assert!(app.handle_scrubber_key(KeyCode::Right), "back to HEAD");
    assert!(
        matches!(app.scrub.view_key, Some((_, true))),
        "HEAD's finished view was kept"
    );
    assert_eq!(
        app.scrub.view.as_ref().unwrap().lines,
        vec!["v1", "v2", "v3"]
    );

    // Step all the way to the root commit and verify it paints over the live buffer.
    assert!(app.handle_scrubber_key(KeyCode::Left));
    assert!(app.handle_scrubber_key(KeyCode::Left), "the root commit");
    settle_scrub_view(&mut app);
    let view = app.scrub.view.as_mut().unwrap();
    assert_eq!(view.lines, vec!["v1"]);
    assert_eq!(
        view.git_mark_at(0),
        Some(crate::widgets::editor::GitMark::Added { staged: false }),
        "a root commit adds every line"
    );
    let screen = draw_screen(&mut app, 120, 30);
    assert!(
        screen.contains("▎v1") && !screen.contains("▎v2"),
        "only the root commit's text shows:\n{screen}"
    );

    // Home drops the view; Esc drops the kept ones with the builder.
    assert!(app.handle_scrubber_key(KeyCode::Home));
    assert!(app.scrub.view.is_none() && app.scrub.view_key.is_none());
    assert!(app.handle_scrubber_key(KeyCode::Esc));
    assert!(app.scrub.views.is_empty() && app.scrub.builder.is_none());
}

/// The repo from #1304: `old.py` gets v1 and v2, is renamed to `new.py`, an
/// unrelated commit lands, then `new.py` gets v3. Returns the repo and the
/// text after each version.
fn renamed_file_repo() -> (tempfile::TempDir, [&'static str; 3]) {
    let tmp = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| git_ok(tmp.path(), args);
    let texts = [
        "def v1():\n    pass\n",
        "def v1():\n    pass\n\ndef v2():\n    pass\n",
        "def v1():\n    pass\n\ndef v2():\n    pass\n\ndef v3():\n    pass\n",
    ];
    git_init_with_identity(tmp.path());
    std::fs::write(tmp.path().join("old.py"), texts[0]).unwrap();
    git(&["add", "old.py"]);
    git(&["commit", "-q", "-m", "v1 in old.py"]);
    std::fs::write(tmp.path().join("old.py"), texts[1]).unwrap();
    git(&["commit", "-q", "-am", "v2"]);
    git(&["mv", "old.py", "new.py"]);
    git(&["commit", "-q", "-m", "rename"]);
    std::fs::write(tmp.path().join("notes.txt"), "unrelated\n").unwrap();
    git(&["add", "notes.txt"]);
    git(&["commit", "-q", "-m", "unrelated"]);
    std::fs::write(tmp.path().join("new.py"), texts[2]).unwrap();
    git(&["commit", "-q", "-am", "v3"]);
    (tmp, texts)
}

fn lines_of(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

/// #1304: scrubbing follows a renamed file back past the rename, marks only
/// real line edits, displays the pre-rename filename in the scrub bar, and
/// still reports newly created files as non-existent before their birth.
#[test]
fn scrubbing_follows_renames_names_old_path_and_marks_unborn_files() {
    let (repo, texts) = renamed_file_repo();
    let mut app = App::new(repo.path().to_path_buf()).unwrap();
    app.editor.open(&repo.path().join("new.py")).unwrap();
    app.scrub_history();
    fn step(app: &mut App) -> &mut crate::widgets::editor::Editor {
        assert!(app.handle_scrubber_key(KeyCode::Left));
        settle_scrub_view(app);
        app.scrub.view.as_mut().unwrap()
    }
    let bar = |app: &mut App| {
        let buf = draw_buffer(app, 120, 30);
        let y = app.scrub.slider.y;
        (0..buf.area.width)
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect::<String>()
    };

    assert_eq!(step(&mut app).lines, lines_of(texts[2]), "v3");
    assert_eq!(step(&mut app).lines, lines_of(texts[1]), "unrelated");
    let view = step(&mut app);
    assert_eq!(view.lines, lines_of(texts[1]), "rename");
    for row in 0..view.lines.len() {
        assert_eq!(
            view.git_mark_at(row),
            None,
            "the rename changed no line, so row {row} has no mark"
        );
    }
    let at_rename = bar(&mut app);
    assert!(!at_rename.contains("old.py"), "{at_rename}");

    let view = step(&mut app);
    assert_eq!(view.lines, lines_of(texts[1]), "v2 shows old.py's text");
    assert_eq!(
        view.git_mark_at(4),
        Some(crate::widgets::editor::GitMark::Added { staged: false }),
        "v2's own change is marked against v1 in old.py"
    );
    assert_eq!(view.git_mark_at(0), None);
    let at_v2 = bar(&mut app);
    assert!(at_v2.contains("2/5 \u{b7} old.py"), "{at_v2}");
    assert_eq!(step(&mut app).lines, lines_of(texts[0]), "v1 in old.py");
    assert!(app.handle_scrubber_key(KeyCode::Esc));

    // Negative: a file created later does not invent pre-creation history.
    app.editor.open(&repo.path().join("notes.txt")).unwrap();
    app.scrub_history();
    for _ in 0..3 {
        assert!(app.handle_scrubber_key(KeyCode::Left));
    }
    settle_scrub_view(&mut app);
    let view = app.scrub.view.as_ref().unwrap();
    assert_eq!(view.lines.len(), 1, "{:?}", view.lines);
    assert!(
        view.lines[0].starts_with("(notes.txt did not exist at "),
        "{:?}",
        view.lines
    );
}

/// #371: typing while scrubbing does not touch the hidden unsaved buffer,
/// switching to another file while scrubbing shows that file at the scrubbed
/// commit, and Esc restores the live buffer with its unsaved edits painted.
#[test]
fn scrubber_protects_unsaved_edits_and_follows_tab_switches() {
    let repo = scrub_repo();
    std::fs::write(repo.path().join("new.txt"), "fresh\n").unwrap();
    let mut app = App::new(repo.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&repo.path().join("a.txt")).unwrap();
    app.editor.lines.push(String::from("UNSAVED LIVE EDIT"));
    app.editor.dirty = true;
    let live = app.editor.lines.clone();

    app.scrub_history();
    assert!(app.handle_scrubber_key(KeyCode::Left), "to HEAD");
    assert_eq!(
        app.scrub.view.as_ref().unwrap().lines,
        vec!["v1", "v2", "v3"]
    );
    app.focus_pane(Pane::Editor);
    app.handle_key(key(KeyCode::Char('x'), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines, live, "the live buffer took no keystroke");
    assert!(app.status.contains("history"), "{}", app.status);

    // Switching tabs while scrubbing renders the new file at the scrubbed commit.
    app.editor
        .open_pinned(&repo.path().join("new.txt"))
        .unwrap();
    draw(&mut app, 120, 30);
    let view = app.scrub.view.as_ref().expect("still scrubbing");
    assert!(
        view.lines[0].contains("new.txt did not exist"),
        "{:?}",
        view.lines
    );

    // Returning to a.txt and closing the scrubber restores the unsaved live view.
    let live_tab = app
        .editor
        .find_tab_with_path(&repo.path().join("a.txt"))
        .expect("a.txt tab");
    app.editor.select(live_tab);
    app.handle_scrubber_key(KeyCode::Esc);
    assert!(app.scrub.view.is_none(), "the historical view is gone");
    assert_eq!(app.editor.lines, live);
    assert!(app.editor.dirty, "dirty state untouched");
    assert!(
        draw_screen(&mut app, 120, 30).contains("UNSAVED LIVE EDIT"),
        "the live buffer is painted again"
    );
}

#[test]
fn a_missing_file_from_a_known_repository_downloads_once_its_host_is_trusted() {
    // #577: the run's versionControlProvenance names the repository and
    // commit; nothing is fetched until the user trusts the host.
    let _guard = relay_test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    with_relay_home(home.path(), || {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("remote.sarif");
        std::fs::write(
            &log,
            r#"{"version":"2.1.0","runs":[{"tool":{"driver":{"name":"ci"}},
              "versionControlProvenance":[{"repositoryUri":"https://github.com/o/r","revisionId":"c0ffee"}],
              "results":[{"message":{"text":"m"},"locations":[{"physicalLocation":{"artifactLocation":{"uri":"src/gone.rs"},"region":{"startLine":2,"startColumn":3}}}]}]}]}"#,
        )
        .unwrap();
        fn fake(url: &str) -> Result<Vec<u8>, String> {
            assert_eq!(
                url,
                "https://raw.githubusercontent.com/o/r/c0ffee/src/gone.rs"
            );
            Ok(b"one\n  two\nthree\n".to_vec())
        }
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.sarif_fetch = fake;
        app.editor.open_preview(&log).unwrap();
        app.editor.sarif.as_mut().unwrap().selected = 1;
        app.open_selected_sarif_result();
        match app.input_prompt.as_ref().map(|p| &p.purpose) {
            Some(crate::widgets::input_prompt::InputPurpose::SarifTrustHost { host, .. }) => {
                assert_eq!(host, "github.com")
            }
            other => panic!("a trust prompt, not {other:?}: {}", app.status),
        }
        assert!(app.sarif_download.is_none(), "nothing fetched before trust");
        // Enter on the empty field trusts the host and downloads.
        app.submit_input_prompt();
        assert!(crate::sarif::resolve::trusted_hosts().contains(&"github.com".to_string()));
        let rx_wait = std::time::Instant::now();
        while app.sarif_download.is_some() && rx_wait.elapsed().as_secs() < 10 {
            app.poll_sarif_download();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let opened = app.editor.path.clone().expect("the download opened");
        assert!(opened.starts_with(croft_cache_dir()), "{opened:?}");
        assert_eq!(opened.file_name().unwrap(), "gone.rs");
        assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (1, 2));

        // Now trusted: the next open downloads without asking.
        let mut again = App::new(tmp.path().to_path_buf()).unwrap();
        again.sarif_fetch = fake;
        again.editor.open_preview(&log).unwrap();
        again.editor.sarif.as_mut().unwrap().selected = 1;
        again.open_selected_sarif_result();
        assert!(again.input_prompt.is_none(), "{}", again.status);
        assert!(again.sarif_download.is_some());
    });
}

/// #371: at a scrubbed commit, Enter opens that version of the file as a
/// tab of its own, and "Diff Scrubbed File to Working Tree" diffs it
/// against the file on disk. Both leave the scrubber and the live buffer
/// (dirty or not) untouched. At the working tree, Enter is ordinary typing.
#[test]
fn the_scrubber_opens_a_commits_version_here_or_diffs_it_to_the_working_tree() {
    let repo = scrub_repo();
    let file = repo.path().join("a.txt");
    // Uncommitted work on disk, and more unsaved in the buffer.
    std::fs::write(&file, "v1\nv2\nv3\nv4\n").unwrap();
    let mut app = App::new(repo.path().to_path_buf()).unwrap();
    app.editor.open(&file).unwrap();
    app.editor.lines.push(String::from("unsaved"));
    app.editor.dirty = true;
    app.scrub_history();
    assert!(
        !app.handle_scrubber_key(KeyCode::Enter),
        "at the working tree there is nothing to open"
    );
    assert!(app.handle_scrubber_key(KeyCode::Left), "to HEAD");
    assert!(app.handle_scrubber_key(KeyCode::Left), "to v2");
    let short = app
        .scrub
        .scrubber
        .as_ref()
        .unwrap()
        .commit()
        .unwrap()
        .short_hash
        .clone();

    assert!(app.handle_scrubber_key(KeyCode::Enter));
    assert!(app.scrub.scrubber.is_none() && app.scrub.view.is_none());
    assert_eq!(
        app.editor.path.as_deref(),
        Some(Path::new(&format!("a.txt @ {short}")))
    );
    assert_eq!(app.editor.lines, vec!["v1", "v2"]);
    let live = app.editor.find_tab_with_path(&file).expect("the live tab");
    app.editor.select(live);
    assert!(app.editor.dirty, "the live buffer keeps its unsaved edit");
    assert_eq!(app.editor.lines.last().map(String::as_str), Some("unsaved"));

    app.scrub_history();
    assert!(app.handle_scrubber_key(KeyCode::Left));
    assert!(app.handle_scrubber_key(KeyCode::Left));
    app.run_command(crate::widgets::command_palette::Command::ScrubDiffToWorkingTree);
    assert!(app.scrub.scrubber.is_none());
    let diff = app.editor.diff.as_ref().expect("a diff tab");
    assert_eq!(diff.left_lines, vec!["v1", "v2"]);
    assert_eq!(
        diff.right_lines,
        vec!["v1", "v2", "v3", "v4", "unsaved"],
        "the working copy as the user has it, unsaved edit included (#1572)"
    );

    // With no scrubbed commit, the commands say so rather than guess.
    app.run_command(crate::widgets::command_palette::Command::ScrubOpenHere);
    assert!(app.status.contains("Step the scrubber"), "{}", app.status);
}

/// #371: the scrubber's slider sits on the editor's bottom row; a click at
/// its left end shows the oldest commit, and dragging to its right end
/// returns to the working tree.
#[test]
fn the_scrubber_slider_seeks_on_click_and_drag() {
    let repo = scrub_repo();
    let mut app = App::new(repo.path().to_path_buf()).unwrap();
    app.editor.open(&repo.path().join("a.txt")).unwrap();
    app.scrub_history();
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    term.draw(|f| app.render(f)).unwrap();
    let track = app.scrub.slider;
    assert!(track.width > 10, "the slider lays out: {track:?}");
    let row: String = (0..120)
        .map(|x| term.backend().buffer()[(x, track.y)].symbol().to_string())
        .collect();
    assert!(row.contains("working tree"), "{row}");
    let mouse = |app: &mut App, kind, column| {
        app.handle_mouse(crossterm::event::MouseEvent {
            kind,
            column,
            row: track.y,
            modifiers: KeyModifiers::NONE,
        });
    };
    mouse(
        &mut app,
        crossterm::event::MouseEventKind::Down(MouseButton::Left),
        track.x,
    );
    assert_eq!(
        app.scrub.view.as_ref().unwrap().lines,
        vec!["v1"],
        "the oldest commit"
    );
    term.draw(|f| app.render(f)).unwrap();
    let row: String = (0..120)
        .map(|x| term.backend().buffer()[(x, track.y)].symbol().to_string())
        .collect();
    // The seam under a `surfaces` theme takes the gap after the label.
    assert!(row.contains(" 1/3"), "{row}");
    // The drag keeps seeking off the row too.
    mouse(
        &mut app,
        crossterm::event::MouseEventKind::Drag(MouseButton::Left),
        track.x + track.width + 5,
    );
    assert!(app.scrub.view.is_none(), "back at the working tree");
    mouse(
        &mut app,
        crossterm::event::MouseEventKind::Up(MouseButton::Left),
        0,
    );
    assert_ne!(app.gesture, Some(Gesture::Scrub));
    assert!(app.scrub.scrubber.is_some(), "the scrubber stays open");
}

/// #371's criterion, measured: after a warm-up pass, holding an arrow key
/// back across up to 200 commits of the biggest source file in this
/// repository stays under a frame (16 ms) per step, the step and the frame
/// it paints. Highlighting a file that big takes far longer than a frame, so
/// a step shows the plain text the builder already split and swaps the
/// finished view in behind it. Needs this checkout's history, so it is
/// ignored by default.
#[test]
#[ignore]
fn scrubbing_the_biggest_file_stays_under_a_frame_per_step() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // Picked at run time, so the file stays the biggest as code moves.
    let biggest = rust_files_under(&root.join("src"))
        .into_iter()
        .max_by_key(|path| std::fs::metadata(path).map_or(0, |m| m.len()))
        .expect("src holds Rust files");
    let lines = std::fs::read_to_string(&biggest).unwrap().lines().count();
    assert!(
        lines >= 20_000,
        "the biggest file, {}, has only {lines} lines: too few to measure a big file",
        biggest.display()
    );
    let mut app = App::new(root.clone()).unwrap();
    app.editor.open(&biggest).unwrap();
    app.scrub_history();
    let steps = app.scrub.scrubber.as_ref().map_or(0, |s| s.len()).min(200);
    assert!(steps > 20, "only {steps} commits to scrub");
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 50)).unwrap();
    term.draw(|f| app.render(f)).unwrap();
    // A held arrow key repeats about 30 times a second; between repeats the
    // main loop takes in what the builder produced.
    let repeat = std::time::Duration::from_millis(33);
    // Warm-up, as the criterion allows: one pass reads every version.
    for _ in 0..steps {
        std::thread::sleep(repeat);
        app.drain_scrub_views();
        app.handle_scrubber_key(KeyCode::Left);
        app.sync_outline();
    }
    app.handle_scrubber_key(KeyCode::Home);
    let mut times = Vec::with_capacity(steps);
    for _ in 0..steps {
        std::thread::sleep(repeat);
        app.drain_scrub_views();
        let t = std::time::Instant::now();
        app.handle_scrubber_key(KeyCode::Left);
        // What the main loop runs between the key and the frame: the
        // Outline follows the commit on screen.
        app.sync_outline();
        term.draw(|f| app.render(f)).unwrap();
        times.push(t.elapsed());
    }
    times.sort();
    let p50 = times[times.len() / 2];
    let p95 = times[times.len() * 95 / 100];
    let max = *times.last().unwrap();
    eprintln!("{steps} steps: p50 {p50:?} p95 {p95:?} max {max:?}");
    assert!(p95 < std::time::Duration::from_millis(16), "p95 {p95:?}");
}

/// What `git push` writes to stderr for a push to GitHub: `remote:`
/// chatter, the destination, then the ref update.
const PUSH_OUTPUT_858: &str = "remote: \nremote: Create a pull request for 'main' on GitHub by visiting:\nremote:      https://github.com/o/r/pull/new/main\nremote: \nTo github.com:o/r.git\n   5a6cd5c..9f1e2d3  main -> main";

/// #858: Push and Commit & Push report one line in the status bar and panel
/// (ref update, up-to-date, chatter-only, rejected ref, or `fatal:`) while
/// keeping git's full output in the Git Output log.
#[test]
fn push_and_commit_and_push_feedback_reports_one_line_and_logs_full_output() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();

    app.finish_commit_and_push(
        String::from("[main 9f1e2d3] fix: one line"),
        Ok(String::from(PUSH_OUTPUT_858)),
    );
    let feedback = app.source_control.commit_feedback.clone().unwrap();
    for text in [&app.status, &feedback] {
        assert!(!text.contains('\n'), "one line: {text:?}");
        assert!(!text.contains("remote:"), "no remote chatter: {text:?}");
        assert!(text.contains("[main 9f1e2d3] fix: one line"), "{text:?}");
        assert!(text.contains("main -> main"), "{text:?}");
    }
    assert!(!app.source_control.commit_feedback_is_error);
    let logged = app.git_output_log.last().cloned().unwrap_or_default();
    assert!(logged.contains("Create a pull request"), "{logged:?}");

    app.finish_push(Ok(String::from(PUSH_OUTPUT_858)));
    assert_eq!(app.status, "Pushed: 5a6cd5c..9f1e2d3 main -> main");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("pushed: 5a6cd5c..9f1e2d3 main -> main")
    );
    let logged = app.git_output_log.last().cloned().unwrap_or_default();
    assert!(
        logged.contains("github.com/o/r/pull/new/main"),
        "{logged:?}"
    );

    let chatter = "remote: Resolving deltas: 100% (2/2)\nremote: \nremote: Done";
    app.finish_push(Ok(String::from(chatter)));
    assert_eq!(app.status, "Pushed");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("pushed")
    );
    app.finish_commit_and_push(
        String::from("[main 9f1e2d3] fix: one line"),
        Ok(String::from(chatter)),
    );
    assert_eq!(
        app.status,
        "Committed & pushed: [main 9f1e2d3] fix: one line"
    );
    app.finish_push(Ok(String::from("Everything up-to-date")));
    assert_eq!(app.status, "Pushed: Everything up-to-date");

    let rejected = "To github.com:o/r.git\n ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs to 'github.com:o/r.git'\nhint: Updates were rejected because the remote contains work that you do\nhint: not have locally.";
    app.finish_commit_and_push(
        String::from("[main 9f1e2d3] fix: one line"),
        Err(String::from(rejected)),
    );
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.status,
        "Commit ok; push failed: [rejected] main -> main (fetch first)"
    );
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("commit ok; push failed: [rejected] main -> main (fetch first)")
    );
    let fatal = "fatal: 'origin' does not appear to be a git repository\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.";
    app.finish_push(Err(String::from(fatal)));
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.status,
        "Push failed: fatal: 'origin' does not appear to be a git repository"
    );
    let logged = app.git_output_log.last().cloned().unwrap_or_default();
    assert!(logged.contains("correct access rights"), "{logged:?}");
}

/// pricing.py as `main` and `feature` both start from it (#858).
const PRICING_858: &str = "TAX_RATE = 0.21\nFREE_SHIPPING_OVER = 50\n\n\ndef shipping(total):\n    if total >= FREE_SHIPPING_OVER:\n        return 0\n    return 3.99\n";

/// A repo on `main` whose `feature` branch writes `feature_pricing` to
/// pricing.py (and adds feature.txt) while `main` raises FREE_SHIPPING_OVER
/// to 75 (#858). With `feature` lowering it to 40, merging or rebasing
/// stops on a conflict in pricing.py; with [`PRICING_858`] unchanged it is
/// clean.
fn pricing_repo_858(feature_pricing: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().to_path_buf();
    let git = |args: &[&str]| git_ok(&p, args);
    git_init(&p);
    for (key, value) in [
        ("user.email", "a@b"),
        ("user.name", "a"),
        ("commit.gpgsign", "false"),
        ("merge.autoStash", "false"),
        ("rebase.autoStash", "false"),
    ] {
        git(&["config", key, value]);
    }
    std::fs::write(p.join("pricing.py"), PRICING_858).unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "base"]);
    git(&["checkout", "-q", "-b", "feature"]);
    std::fs::write(p.join("pricing.py"), feature_pricing).unwrap();
    std::fs::write(p.join("feature.txt"), "feature\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "feature: lower free shipping"]);
    git(&["checkout", "-q", "main"]);
    std::fs::write(
        p.join("pricing.py"),
        PRICING_858.replace("OVER = 50", "OVER = 75"),
    )
    .unwrap();
    git(&["commit", "-qam", "main: raise free shipping"]);
    tmp
}

/// [`pricing_repo_858`] whose merge or rebase stops on a conflict.
fn conflicting_pricing_repo_858() -> tempfile::TempDir {
    pricing_repo_858(&PRICING_858.replace("OVER = 50", "OVER = 40"))
}

/// A Branch submenu verb (Merge, Rebase, Delete Branch) on `branch`, the
/// way a user runs it: the SCM menu opens the branch picker, the name is
/// typed, Enter.
fn pick_branch_858(app: &mut App, action: crate::widgets::scm_menu::ScmAction, branch: &str) {
    app.dispatch_scm_action(action);
    assert!(app.branch_picker.is_some(), "{action:?} opens the picker");
    type_keys(app, branch);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    wait_for_git_net(app);
}

/// #858: Merge and Rebase name conflicts instead of `Auto-merging` / progress
/// lines, keep both streams in the Git Output log, and report clean results
/// (auto-merged, plain disjoint, and rebased) on one line.
#[test]
fn merge_and_rebase_feedback_reports_conflicts_and_clean_results_on_one_line() {
    use crate::widgets::scm_menu::ScmAction;
    let tmp = conflicting_pricing_repo_858();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);

    pick_branch_858(&mut app, ScmAction::Merge, "feature");
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("Merge: 1 conflict (pricing.py)")
    );
    assert_eq!(app.status, "Merge: 1 conflict (pricing.py)");
    let logged = app.git_output_log.last().cloned().unwrap_or_default();
    assert!(logged.starts_with("$ git merge"), "{logged:?}");
    assert!(
        logged.contains("Auto-merging pricing.py")
            && logged.contains("CONFLICT (content): Merge conflict in pricing.py"),
        "the Git Output log keeps git's whole text: {logged:?}"
    );

    git_ok(tmp.path(), &["merge", "--abort"]);
    pick_branch_858(&mut app, ScmAction::Rebase, "feature");
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("Rebase: 1 conflict (pricing.py)")
    );
    assert_eq!(app.status, "Rebase: 1 conflict (pricing.py)");
    let logged = app.git_output_log.last().cloned().unwrap_or_default();
    assert!(
        logged.contains("CONFLICT (content): Merge conflict in pricing.py")
            && logged.contains("could not apply"),
        "the Git Output log has both of git's streams: {logged:?}"
    );

    // Clean auto-merged merge and clean rebase report git's result line.
    let tmp = pricing_repo_858(&PRICING_858.replace("3.99", "4.99"));
    let orig_main = git_stdout(tmp.path(), &["rev-parse", "HEAD"]);
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    pick_branch_858(&mut app, ScmAction::Merge, "feature");
    assert!(!app.source_control.commit_feedback_is_error);
    assert_eq!(app.status, "Merged: Merge made by the 'ort' strategy.");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("Merged: Merge made by the 'ort' strategy.")
    );
    git_ok(tmp.path(), &["reset", "-q", "--hard", &orig_main]);
    pick_branch_858(&mut app, ScmAction::Rebase, "feature");
    assert!(!app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.status,
        "Rebased: Successfully rebased and updated refs/heads/main."
    );

    // Disjoint clean merge reports the same one-line success and logs files.
    let tmp = pricing_repo_858(PRICING_858);
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    pick_branch_858(&mut app, ScmAction::Merge, "feature");
    assert!(!app.source_control.commit_feedback_is_error);
    assert_eq!(app.status, "Merged: Merge made by the 'ort' strategy.");
    let logged = app.git_output_log.last().cloned().unwrap_or_default();
    assert!(logged.contains("feature.txt"), "{logged:?}");
}

/// #858: a failed op names the operation, "Merge failed" or "Rebase
/// failed", not the past tense its success uses ("Merged failed",
/// "Rebased failed"), and a failure with no conflict names git's `error:`
/// or `fatal:` line. Covers the branch picker (including Delete Branch mode),
/// an input prompt and a worker op.
#[test]
fn a_failed_scm_op_names_the_operation_and_git_s_error_line() {
    use crate::widgets::scm_menu::ScmAction;
    let tmp = conflicting_pricing_repo_858();
    // A local edit the merge would overwrite, and that rebase refuses.
    std::fs::write(tmp.path().join("pricing.py"), "TAX_RATE = 0.2\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    let one_line = |app: &App| {
        assert!(app.source_control.commit_feedback_is_error);
        assert_eq!(
            app.source_control.commit_feedback.as_deref(),
            Some(app.status.as_str())
        );
        assert!(!app.status.contains('\n'), "{:?}", app.status);
    };

    pick_branch_858(&mut app, ScmAction::Merge, "feature");
    assert_eq!(
        app.status,
        "Merge failed: error: Your local changes to the following files would be overwritten by merge: pricing.py"
    );
    one_line(&app);

    pick_branch_858(&mut app, ScmAction::Rebase, "feature");
    assert_eq!(
        app.status,
        "Rebase failed: error: cannot rebase: You have unstaged changes."
    );
    one_line(&app);

    // A non-current local branch checked out in a linked worktree cannot be
    // deleted; Delete Branch still lists it and surfaces git's `error:` line.
    let wt_dir = tempfile::tempdir().unwrap();
    let wt_path = wt_dir.path().join("busy-wt");
    git_ok(
        tmp.path(),
        &["worktree", "add", "-b", "busy", wt_path.to_str().unwrap()],
    );
    pick_branch_858(&mut app, ScmAction::DeleteBranch, "busy");
    assert!(
        app.status
            .starts_with("Delete branch failed: error: cannot delete branch 'busy'"),
        "{:?}",
        app.status
    );
    one_line(&app);

    git_ok(tmp.path(), &["tag", "v1"]);
    app.dispatch_scm_action(ScmAction::CreateTag);
    append_and_submit_prompt(&mut app, "v1");
    // The optional message (#1582), left blank.
    app.submit_input_prompt();
    wait_for_git_net(&mut app);
    assert_eq!(
        app.status,
        "Create tag failed: fatal: tag 'v1' already exists"
    );
    one_line(&app);

    // No upstream: a worker op, reported when it lands.
    test_git(tmp.path())
        .args(["checkout", "-q", "--", "."])
        .status()
        .unwrap();
    app.dispatch_scm_action(ScmAction::PullRebase);
    wait_for_git_net(&mut app);
    assert_eq!(
        app.status,
        "Pull (rebase) failed: There is no tracking information for the current branch."
    );
    one_line(&app);
}

/// #858: Stash pop reports the dropped entry on one line when clean, and
/// Stash pop / Pull / Sync name conflicts on one line while logging git's
/// full text.
#[test]
fn stash_pop_and_sync_conflict_feedback_reports_one_line() {
    let tmp = make_committed_repo();
    let git = |args: &[&str]| git_ok(tmp.path(), args);
    std::fs::write(tmp.path().join("seed.txt"), "stashed\n").unwrap();
    git(&["stash", "-q"]);
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.stash_pop_source_control();
    assert!(!app.source_control.commit_feedback_is_error);
    assert!(
        app.status
            .starts_with("Stash popped: Dropped refs/stash@{0} ("),
        "{:?}",
        app.status
    );
    assert!(
        app.source_control
            .commit_feedback
            .as_deref()
            .is_some_and(|f| f.starts_with("popped: Dropped refs/stash@{0} (")),
        "{:?}",
        app.source_control.commit_feedback
    );
    assert_one_line_858(&app);

    git(&["stash", "-q"]);
    std::fs::write(tmp.path().join("seed.txt"), "committed\n").unwrap();
    git(&["commit", "-qam", "conflicting"]);
    app.stash_pop_source_control();
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(app.status, "Stash pop: 1 conflict (seed.txt)");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("stash pop: 1 conflict (seed.txt)")
    );
    let logged = app.git_output_log.last().cloned().unwrap_or_default();
    assert!(logged.contains("Auto-merging seed.txt"), "{logged:?}");

    // Git's text for a pull that fetched, then stopped merging.
    let pull = "Auto-merging pricing.py\nCONFLICT (content): Merge conflict in pricing.py\nAutomatic merge failed; fix conflicts and then commit the result.\nFrom github.com:o/r\n   5a6cd5c..9f1e2d3  main       -> origin/main";
    app.finish_pull(Err(String::from(pull)));
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(app.status, "Pull: 1 conflict (pricing.py)");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("pull: 1 conflict (pricing.py)")
    );
    let logged = app.git_output_log.last().cloned().unwrap_or_default();
    assert!(logged.contains("5a6cd5c..9f1e2d3"), "{logged:?}");

    app.finish_sync(Err(String::from(pull)), None);
    assert_eq!(app.status, "Sync failed on pull: 1 conflict (pricing.py)");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("sync: pull failed: 1 conflict (pricing.py)")
    );
}

/// Draw the whole app and return the frame (#858).
fn draw_858(
    term: &mut ratatui::Terminal<ratatui::backend::TestBackend>,
    app: &mut App,
) -> ratatui::buffer::Buffer {
    term.draw(|f| app.render(f)).unwrap();
    term.backend().buffer().clone()
}

/// Assert that `feedback`, shown in the Source Control panel, changes no
/// cell of its row from the panel's right border to the screen's edge,
/// over whatever the editor shows there, and return that row (#858). Only
/// that row is compared: the feedback is one line, and the editor's other
/// rows may change between frames as the git worker reports.
fn assert_feedback_stays_in_the_panel_858(
    term: &mut ratatui::Terminal<ratatui::backend::TestBackend>,
    app: &mut App,
    feedback: &str,
) -> u16 {
    app.source_control.commit_feedback = None;
    draw_858(term, app);
    let bare = draw_858(term, app);
    app.source_control.commit_feedback = Some(feedback.to_string());
    let shown = draw_858(term, app);
    let panel = app.source_control.last_area;
    let width = shown.area.width;
    assert!(
        panel.width > 0 && panel.right() < width,
        "the panel sits left of the editor: {panel:?}"
    );
    let head: String = feedback.chars().take(12).collect();
    let row = (panel.top()..panel.bottom())
        .find(|&y| {
            (panel.left()..panel.right())
                .map(|x| shown[(x, y)].symbol())
                .collect::<String>()
                .contains(&head)
        })
        .unwrap_or_else(|| panic!("the panel shows {head:?}"));
    for x in panel.right() - 1..width {
        assert_eq!(
            shown[(x, row)].symbol(),
            bare[(x, row)].symbol(),
            "cell ({x}, {row}) from the Source Control panel's right border on changed with feedback {feedback:?}"
        );
    }
    row
}

/// Assert that `row` crosses the merge editor's source panes below their
/// titles, where the panes paint only their text and the cells between
/// show whatever was drawn there first, as in the issue's frames (#858).
fn assert_row_crosses_the_merge_panes_858(app: &App, row: u16) {
    let panes = app
        .editor
        .merge
        .as_ref()
        .expect("the merge editor is up")
        .last_panes_area;
    assert!(
        row > panes.y + 1 && row + 1 < panes.bottom(),
        "the feedback row {row} crosses the source panes {panes:?}"
    );
}

/// #858, the issue's frames: with the merge editor open, the Source
/// Control feedback, first the merge's conflict and then, once it is
/// resolved, a merge commit's long subject, paints nothing past the panel.
/// The merge editor paints only its text cells, so feedback drawn past the
/// panel showed through between them.
#[test]
fn scm_feedback_paints_nothing_over_the_merge_editor() {
    use crate::widgets::scm_menu::ScmAction;
    let tmp = conflicting_pricing_repo_858();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    pick_branch_858(&mut app, ScmAction::Merge, "feature");
    let conflict = app
        .source_control
        .commit_feedback
        .clone()
        .expect("the merge reports");
    let idx = wait_for_conflicted_entry(&mut app);
    app.open_source_control_entry(idx);
    assert!(app.editor.merge.is_some(), "the merge editor is up");
    // Tall enough that the feedback row crosses the source panes rather
    // than the RESULT bar, which the merge editor paints edge to edge.
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(150, 60)).unwrap();
    let row = assert_feedback_stays_in_the_panel_858(&mut term, &mut app, &conflict);
    assert_row_crosses_the_merge_panes_858(&app, row);

    // Resolve, stage, and commit the merge with a subject longer than the
    // panel.
    app.run_command(crate::widgets::command_palette::Command::MergeAcceptAllIncoming);
    app.complete_merge();
    assert!(app.status.contains("Merge complete"), "{:?}", app.status);
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.message =
        "Merge branch 'feature': keep the lower free-shipping threshold for EU customers"
            .to_string();
    app.source_control.message_cursor = app.source_control.message.chars().count();
    app.commit_source_control();
    wait_for_git_net(&mut app);
    let subject = app
        .source_control
        .commit_feedback
        .clone()
        .unwrap_or_default();
    assert!(
        subject.starts_with("[main ") && subject.ends_with("for EU customers"),
        "the commit's first line: {subject:?}"
    );
    assert!(app.editor.merge.is_some(), "the merge editor is still up");
    let row = assert_feedback_stays_in_the_panel_858(&mut term, &mut app, &subject);
    assert_row_crosses_the_merge_panes_858(&app, row);
}

/// Local settings for a #858 fixture repo: an identity, no signing and
/// no push negotiation from the user's global config, and how `git pull`
/// reconciles (`pull.rebase`).
fn configure_858(dir: &std::path::Path, pull_rebase: &str) {
    for (key, value) in [
        ("user.email", "a@b"),
        ("user.name", "a"),
        ("commit.gpgsign", "false"),
        ("push.negotiate", "false"),
        ("pull.rebase", pull_rebase),
    ] {
        git_ok(dir, &["config", key, value]);
    }
}

/// A bare remote on `main`; `theirs`, a clone that pushes to it; and
/// `mine`, the clone the app opens (#858).
struct Remote858 {
    _dir: tempfile::TempDir,
    bare: std::path::PathBuf,
    theirs: std::path::PathBuf,
    mine: std::path::PathBuf,
}

/// [`Remote858`] with f.txt ("one") on `main` in all three; `mine` pulls
/// the way `pull_rebase` says.
fn remote_858(pull_rebase: &str) -> Remote858 {
    let dir = tempfile::tempdir().unwrap();
    let bare = dir.path().join("remote.git");
    let theirs = dir.path().join("theirs");
    let mine = dir.path().join("mine");
    std::fs::create_dir(&theirs).unwrap();
    git_ok(
        dir.path(),
        &["init", "-q", "--bare", "-b", "main", "remote.git"],
    );
    git_init(&theirs);
    configure_858(&theirs, "false");
    std::fs::write(theirs.join("f.txt"), "one\n").unwrap();
    git_ok(&theirs, &["add", "-A"]);
    git_ok(&theirs, &["commit", "-qm", "one"]);
    git_ok(
        &theirs,
        &["remote", "add", "origin", bare.to_str().unwrap()],
    );
    git_ok(&theirs, &["push", "-q", "-u", "origin", "main"]);
    git_ok(dir.path(), &["clone", "-q", bare.to_str().unwrap(), "mine"]);
    configure_858(&mine, pull_rebase);
    Remote858 {
        _dir: dir,
        bare,
        theirs,
        mine,
    }
}

/// Commit `text` to `file` in `repo`.
fn commit_858(repo: &std::path::Path, file: &str, text: &str) {
    std::fs::write(repo.join(file), text).unwrap();
    git_ok(repo, &["add", "-A"]);
    git_ok(repo, &["commit", "-qm", file]);
}

/// #858: Pull and Sync report up-to-date, fast-forward, merge+push, rebasing
/// pull, non-ff failure, and merge conflicts on one line while logging git's
/// full output.
#[test]
fn pull_and_sync_feedback_reports_results_and_conflicts_on_one_line() {
    let r = remote_858("false");
    let mut app = App::new(r.mine.clone()).unwrap();

    // Up-to-date pull and sync still report both messages cleanly.
    app.pull_source_control();
    wait_for_git_net(&mut app);
    assert_eq!(app.status, "Pulled: Already up to date.");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("pulled: Already up to date.")
    );
    app.sync_source_control();
    wait_for_git_net(&mut app);
    assert_eq!(
        app.status,
        "Synced: pulled: Already up to date. | pushed: Everything up-to-date"
    );

    // Fast-forward pull reports Fast-forward on one line and logs full output.
    commit_858(&r.theirs, "f.txt", "one\ntwo\n");
    git_ok(&r.theirs, &["push", "-q"]);
    app.pull_source_control();
    wait_for_git_net(&mut app);
    assert_eq!(app.status, "Pulled: Fast-forward");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("pulled: Fast-forward")
    );
    assert!(!app.source_control.commit_feedback_is_error);
    let logged = app.git_output_log.last().cloned().unwrap_or_default();
    assert!(
        logged.starts_with("$ git pull")
            && logged.contains("Updating ")
            && logged.contains("f.txt"),
        "the Git Output log keeps git's whole text: {logged:?}"
    );

    // Diverged clean Sync reports both halves on one line and logs both commands.
    commit_858(&r.theirs, "f.txt", "one\ntwo\nthree\n");
    git_ok(&r.theirs, &["push", "-q"]);
    commit_858(&r.mine, "g.txt", "mine\n");
    app.sync_source_control();
    wait_for_git_net(&mut app);
    assert!(!app.source_control.commit_feedback_is_error);
    assert!(
        app.status
            .starts_with("Synced: pulled: Merge made by the 'ort' strategy. | pushed: ")
            && app.status.ends_with(" main -> main"),
        "{:?}",
        app.status
    );
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some(app.status.replacen("Synced", "synced", 1).as_str())
    );
    assert_one_line_858(&app);
    let log = app.git_output_log.join("\n");
    assert!(
        log.contains("$ git pull") && log.contains("$ git push") && log.contains("To "),
        "{log:?}"
    );

    // Rebasing pull reports the rebase result, not the fetch URL.
    git_ok(&r.theirs, &["pull", "-q", "--ff-only"]);
    git_ok(&r.mine, &["config", "pull.rebase", "true"]);
    commit_858(&r.theirs, "f.txt", "one\ntwo\nthree\nfour\n");
    git_ok(&r.theirs, &["push", "-q"]);
    commit_858(&r.mine, "h.txt", "mine2\n");
    app.pull_source_control();
    wait_for_git_net(&mut app);
    assert_eq!(
        app.status,
        "Pulled: Successfully rebased and updated refs/heads/main."
    );
    assert_one_line_858(&app);

    // Failed ff-only pull names fatal:, then conflicted pull names the conflict.
    git_ok(&r.mine, &["config", "pull.rebase", "false"]);
    git_ok(&r.mine, &["config", "pull.ff", "only"]);
    commit_858(&r.theirs, "f.txt", "one\ntwo\nthree\nfour\ntheirs\n");
    git_ok(&r.theirs, &["push", "-q"]);
    commit_858(&r.mine, "f.txt", "one\ntwo\nthree\nfour\nmine\n");
    app.pull_source_control();
    wait_for_git_net(&mut app);
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.status,
        "Pull failed: fatal: Not possible to fast-forward, aborting."
    );
    assert_one_line_858(&app);

    git_ok(&r.mine, &["config", "pull.ff", "false"]);
    app.pull_source_control();
    wait_for_git_net(&mut app);
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(app.status, "Pull: 1 conflict (f.txt)");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("pull: 1 conflict (f.txt)")
    );
}

/// #858: Fetch and Force-push report ref updates rather than remote URLs,
/// Fetch records in the Git Output log, and a Sync whose push is refused by a
/// remote hook names the rejected ref on one line.
#[test]
fn fetch_force_push_and_rejected_sync_report_ref_updates() {
    use crate::widgets::scm_menu::ScmAction;
    let r = remote_858("false");
    commit_858(&r.theirs, "f.txt", "one\ntwo\n");
    git_ok(&r.theirs, &["push", "-q"]);
    let mut app = App::new(r.mine.clone()).unwrap();
    app.dispatch_scm_action(ScmAction::Fetch);
    wait_for_git_net(&mut app);
    assert!(
        app.status.starts_with("Fetched: ") && app.status.ends_with(" main -> origin/main"),
        "{:?}",
        app.status
    );
    assert!(
        app.git_output_log.iter().any(|l| l.contains("fetch")),
        "every dispatched git op appends to the git output log; saw {:?}",
        app.git_output_log,
    );
    assert_one_line_858(&app);

    git_ok(&r.mine, &["merge", "-q", "--ff-only", "origin/main"]);
    commit_858(&r.mine, "g.txt", "mine\n");
    git_ok(&r.mine, &["push", "-q"]);
    git_ok(
        &r.mine,
        &["commit", "-q", "--amend", "-m", "g.txt, reworded"],
    );
    app.dispatch_scm_action(ScmAction::PushForce);
    wait_for_git_net(&mut app);
    assert!(
        app.status.starts_with("Force-pushed: ")
            && app.status.ends_with(" main -> main (forced update)"),
        "{:?}",
        app.status
    );
    assert_one_line_858(&app);

    let hook = r.bare.join("hooks").join("pre-receive");
    std::fs::write(&hook, "#!/bin/sh\necho 'no pushes today' >&2\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    commit_858(&r.mine, "h.txt", "rejected\n");
    app.sync_source_control();
    wait_for_git_net(&mut app);
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.status,
        "Sync: pull ok; push failed: [remote rejected] main -> main (pre-receive hook declined)"
    );
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("pull ok; push failed: [remote rejected] main -> main (pre-receive hook declined)")
    );
    let log = app.git_output_log.join("\n");
    assert!(log.contains("no pushes today"), "{log:?}");
}

/// #858: switching branches (clean carry-over and refused overwrite) and
/// failed clones each report a single concise line in status and feedback.
#[test]
fn branch_switch_and_failed_clone_report_one_line() {
    use crate::widgets::scm_menu::ScmAction;
    let tmp = make_committed_repo();
    configure_858(tmp.path(), "false");
    git_ok(tmp.path(), &["branch", "feature"]);
    std::fs::write(tmp.path().join("seed.txt"), "edited\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    pick_branch_858(&mut app, ScmAction::CheckoutTo, "feature");
    assert!(!app.source_control.commit_feedback_is_error);
    assert_eq!(app.status, "Switched to feature");
    assert_eq!(
        app.source_control.commit_feedback.as_deref(),
        Some("Switched to feature")
    );

    git_ok(tmp.path(), &["stash", "-q"]);
    git_ok(tmp.path(), &["checkout", "-q", "main"]);
    commit_858(tmp.path(), "seed.txt", "main moved\n");
    git_ok(tmp.path(), &["checkout", "-q", "feature"]);
    git_ok(tmp.path(), &["stash", "pop", "-q"]);
    pick_branch_858(&mut app, ScmAction::CheckoutTo, "main");
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.status,
        "Branch: error: Your local changes to the following files would be overwritten by checkout: seed.txt"
    );
    assert_one_line_858(&app);

    let clone_tmp = tempfile::tempdir().unwrap();
    let ws = clone_tmp.path().join("ws");
    let not_a_repo = clone_tmp.path().join("elsewhere").join("notrepo");
    std::fs::create_dir(&ws).unwrap();
    std::fs::create_dir_all(&not_a_repo).unwrap();
    let url = format!("file://{}", not_a_repo.display());
    let mut app = App::new(ws).unwrap();
    let err = crate::git::clone_into(clone_tmp.path(), &url)
        .map(|_| ())
        .expect_err("nothing to clone");
    assert!(err.contains('\n'), "git's text runs to lines: {err:?}");
    app.finish_clone(Err(err), clone_tmp.path());
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.status,
        format!(
            "Clone failed: fatal: '{}' does not appear to be a git repository",
            not_a_repo.display()
        )
    );
    assert_one_line_858(&app);
}

/// A repo on `feature` with a local edit to line 5 of `seed.txt`, where
/// `main` has since changed line 1: switching to `main` would overwrite
/// the edit, so git refuses (#925).
fn blocked_switch_repo_925() -> tempfile::TempDir {
    let tmp = make_committed_repo();
    configure_858(tmp.path(), "false");
    commit_858(tmp.path(), "seed.txt", "one\ntwo\nthree\nfour\nfive\n");
    git_ok(tmp.path(), &["checkout", "-qb", "feature"]);
    git_ok(tmp.path(), &["checkout", "-q", "main"]);
    commit_858(tmp.path(), "seed.txt", "ONE\ntwo\nthree\nfour\nfive\n");
    git_ok(tmp.path(), &["checkout", "-q", "feature"]);
    std::fs::write(tmp.path().join("seed.txt"), "one\ntwo\nthree\nfour\nFIVE\n").unwrap();
    tmp
}

/// #925: a switch blocked by local changes offers BlockedSwitch: Esc cancels,
/// Stash & Checkout stashes and switches, Migrate Changes brings clean edits
/// along with no stash left, and conflicting migrations name the conflict and
/// keep the stash.
#[test]
fn blocked_switch_offers_stash_and_checkout_and_migrate_changes() {
    use crate::widgets::scm_menu::ScmAction;
    let tmp = blocked_switch_repo_925();
    let seed = tmp.path().join("seed.txt");
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);

    pick_branch_858(&mut app, ScmAction::CheckoutTo, "main");
    assert!(app.branch_picker.is_none(), "the offer replaces the picker");
    assert_eq!(
        app.list_picker.as_ref().map(|p| p.purpose),
        Some(crate::widgets::list_picker::ListPurpose::BlockedSwitch)
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(git_ok(tmp.path(), &["branch", "--show-current"]), "feature");
    assert_eq!(git_ok(tmp.path(), &["stash", "list"]), "");

    pick_branch_858(&mut app, ScmAction::CheckoutTo, "main");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(git_ok(tmp.path(), &["branch", "--show-current"]), "main");
    assert_eq!(
        std::fs::read_to_string(&seed).unwrap(),
        "ONE\ntwo\nthree\nfour\nfive\n"
    );
    assert_eq!(git_ok(tmp.path(), &["stash", "list"]).lines().count(), 1);
    assert!(!app.source_control.commit_feedback_is_error);
    assert_eq!(app.status, "Stashed your changes and switched to main");

    // Clean migration pops the edit onto main and drops the stash.
    git_ok(tmp.path(), &["switch", "-q", "feature"]);
    git_ok(tmp.path(), &["stash", "pop", "-q"]);
    pick_branch_858(&mut app, ScmAction::CheckoutTo, "main");
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(git_ok(tmp.path(), &["branch", "--show-current"]), "main");
    assert_eq!(
        std::fs::read_to_string(&seed).unwrap(),
        "ONE\ntwo\nthree\nfour\nFIVE\n"
    );
    assert_eq!(git_ok(tmp.path(), &["stash", "list"]), "");
    assert_eq!(app.status, "Switched to main with your changes");

    // Conflicting migration names the conflict and preserves the stash.
    git_ok(tmp.path(), &["checkout", "-q", "--", "seed.txt"]);
    git_ok(tmp.path(), &["switch", "-q", "feature"]);
    std::fs::write(&seed, "uno\ntwo\nthree\nfour\nfive\n").unwrap();
    pick_branch_858(&mut app, ScmAction::CheckoutTo, "main");
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(git_ok(tmp.path(), &["branch", "--show-current"]), "main");
    assert_eq!(
        app.status,
        "Switched to main \u{b7} Migrate changes: 1 conflict (seed.txt)"
    );
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(git_ok(tmp.path(), &["stash", "list"]).lines().count(), 1);
}

/// #925 negative: a `post-checkout` hook that pushes a stash of its own
/// during the switch leaves that stash where it is. Migrate Changes pops
/// the stash it made, which a plain `git stash pop` would have skipped for
/// the hook's newer one, leaving the edit stashed.
#[cfg(unix)]
#[test]
fn migrate_changes_pops_its_own_stash_when_a_checkout_hook_stashes_too() {
    use crate::widgets::scm_menu::ScmAction;
    use std::os::unix::fs::PermissionsExt;
    let tmp = blocked_switch_repo_925();
    let hook = tmp.path().join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        "#!/bin/sh\necho hook > hook.txt\ngit stash push -q -u -m hook\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    pick_branch_858(&mut app, ScmAction::CheckoutTo, "main");
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(git_ok(tmp.path(), &["branch", "--show-current"]), "main");
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("seed.txt")).unwrap(),
        "ONE\ntwo\nthree\nfour\nFIVE\n"
    );
    assert!(
        !tmp.path().join("hook.txt").exists(),
        "the hook's stash stays put"
    );
    let stashes = git_ok(tmp.path(), &["stash", "list"]);
    assert_eq!(stashes.lines().count(), 1, "{stashes}");
    assert!(stashes.contains("hook"), "{stashes}");
    assert_eq!(app.status, "Switched to main with your changes");
}

/// #925 / #1438: Stash & Checkout prompts to save an unsaved tab first,
/// stashes the saved buffer on Save All & Stash, and cancels cleanly if the
/// branch was switched externally while the prompt waited.
#[test]
fn stash_and_checkout_prompts_for_unsaved_tab_and_aborts_if_branch_changes() {
    use crate::widgets::scm_menu::ScmAction;
    {
        let tmp = blocked_switch_repo_925();
        let seed = tmp.path().join("seed.txt");
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.set_sidebar_view(SidebarView::SourceControl);
        app.editor.open_pinned(&seed).unwrap();
        app.editor.insert_str("zero\n");
        assert!(app.editor.dirty);
        pick_branch_858(&mut app, ScmAction::CheckoutTo, "main");
        app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
            .unwrap();
        let pending = app.pending_unsaved_scm.as_ref().expect("the prompt opens");
        assert_eq!(pending.op, ScmWrite::StashAndSwitch);
        assert_eq!(git_ok(tmp.path(), &["branch", "--show-current"]), "feature");
        assert_eq!(git_ok(tmp.path(), &["stash", "list"]), "");
        app.handle_key(key(KeyCode::Char('s'), KeyModifiers::NONE))
            .unwrap();
        assert!(app.pending_unsaved_scm.is_none());
        assert_eq!(git_ok(tmp.path(), &["branch", "--show-current"]), "main");
        assert_eq!(
            git_ok(tmp.path(), &["show", "stash@{0}:seed.txt"]),
            "zero\none\ntwo\nthree\nfour\nFIVE"
        );
        assert_eq!(app.status, "Stashed your changes and switched to main");
    }

    {
        let tmp = blocked_switch_repo_925();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.set_sidebar_view(SidebarView::SourceControl);
        app.editor
            .open_pinned(&tmp.path().join("seed.txt"))
            .unwrap();
        app.editor.insert_str("zero\n");
        pick_branch_858(&mut app, ScmAction::CheckoutTo, "main");
        app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
            .unwrap();
        assert!(app.pending_unsaved_scm.is_some(), "the prompt opens");
        git_ok(tmp.path(), &["switch", "-q", "-c", "elsewhere"]);
        app.handle_key(key(KeyCode::Char('s'), KeyModifiers::NONE))
            .unwrap();
        assert_eq!(
            git_ok(tmp.path(), &["branch", "--show-current"]),
            "elsewhere"
        );
        assert_eq!(git_ok(tmp.path(), &["stash", "list"]), "");
        assert_eq!(
            app.status,
            "Stash & Checkout cancelled: the branch changed since the switch was refused"
        );
    }
}

/// #1285: Revert File drops unsaved edits in one undoable step, leaves clean
/// tabs with no undo entry, and leaves untitled buffers untouched.
#[test]
fn revert_file_restores_disk_text_supports_undo_and_handles_clean_or_untitled() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.insert_str("scratch");
    revert_file(&mut app);
    assert_eq!(app.editor.lines, vec!["scratch"]);
    assert!(app.status.contains("no file"), "{}", app.status);

    let report = tmp.path().join("report.py");
    std::fs::write(&report, "def total(xs):\n    return sum(xs)\n").unwrap();
    app.editor.open_pinned(&report).unwrap();
    app.focus = Pane::Editor;
    revert_file(&mut app);
    assert_eq!(
        app.editor.lines,
        vec!["def total(xs):", "    return sum(xs)"]
    );
    assert!(!app.editor.undo(), "clean tab adds no undo step");
    assert!(app.status.contains("no unsaved changes"), "{}", app.status);

    app.editor.insert_str("# draft ");
    assert!(app.editor.dirty);
    revert_file(&mut app);
    assert_eq!(
        app.editor.lines,
        vec!["def total(xs):", "    return sum(xs)"]
    );
    assert!(!app.editor.dirty);
    assert_eq!(app.status, "Reverted report.py");
    assert_eq!(
        std::fs::read_to_string(&report).unwrap(),
        "def total(xs):\n    return sum(xs)\n",
        "the file on disk is not touched"
    );
    assert!(app.editor.undo());
    assert_eq!(app.editor.lines[0], "# draft def total(xs):");
    assert!(app.editor.dirty, "the restored edits are unsaved again");
    assert!(app.editor.redo());
    assert_eq!(app.editor.lines[0], "def total(xs):");
}

/// Non-UTF-8 Source Control diffs decode via the open tab's encoding
/// (Windows-1252) or BOM when closed (UTF-16), and refuse hunk staging so
/// UTF-8 patch bytes never corrupt non-UTF-8 blobs.
#[test]
fn non_utf8_source_control_diffs_decode_and_refuse_hunk_staging() {
    let (tmp, f) = encoded_repo("latin1.txt", LATIN1_HEAD, LATIN1_ADDED);
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.editor
        .reopen_with_encoding(encoding_rs::WINDOWS_1252)
        .unwrap();
    wait_for_changes(&mut app, |a| {
        a.source_control
            .entries
            .iter()
            .any(|e| e.path == "latin1.txt")
    });
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "latin1.txt")
        .unwrap();
    app.open_source_control_entry(idx);
    let diff = app
        .editor
        .diff
        .as_ref()
        .unwrap_or_else(|| panic!("no diff opened: {}", app.status));
    assert_eq!(diff.left_lines[1], "Müller;Köln");
    assert_eq!(
        diff.right_lines.last().map(String::as_str),
        Some("Zoë;Zürich")
    );
    let changed = diff
        .rows
        .iter()
        .filter(|r| !matches!(r, crate::diff::DiffRow::Equal { .. }))
        .count();
    assert_eq!(changed, 1, "only the added line differs");
    app.stage_hunk_at_caret();
    assert!(app.status.contains("windows-1252"), "{}", app.status);
    assert_eq!(
        git_stdout_untrimmed(tmp.path(), &["diff", "--cached", "--name-only"]),
        ""
    );

    let utf16 = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let head = [&[0xff, 0xfe][..], &utf16("one\ntwo\n")].concat();
    let (tmp, _) = encoded_repo("app.rc", &head, &utf16("three\n"));
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    wait_for_changes(&mut app, |a| {
        a.source_control.entries.iter().any(|e| e.path == "app.rc")
    });
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "app.rc")
        .unwrap();
    app.open_source_control_entry(idx);
    let diff = app
        .editor
        .diff
        .as_ref()
        .unwrap_or_else(|| panic!("no diff opened: {}", app.status));
    assert_eq!(diff.left_lines, ["one", "two"]);
    assert_eq!(diff.right_lines.last().map(String::as_str), Some("three"));
}

/// Workspace `tl/` holding the repo `tl/sub/` (#1227): the workspace root
/// is in no repo, so its worker has no `repo_root`.
fn nested_repo_1227() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let sub = tmp.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    git_init_with_identity(&sub);
    let f = sub.join("plain.txt");
    std::fs::write(&f, "one\ntwo\n").unwrap();
    for args in [vec!["add", "."], vec!["commit", "-m", "plain", "--quiet"]] {
        let _ = git_succeeds(&sub, &args);
    }
    (tmp, f)
}

/// #1227: git gutter baselines resolve from a repository nested below the
/// workspace root and stay empty for files outside any repository.
#[test]
fn git_gutter_baseline_resolves_nested_repo_and_ignores_outside_files() {
    let (tmp, f) = nested_repo_1227();
    let loose = tmp.path().join("loose.txt");
    std::fs::write(&loose, "x\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();

    app.editor.open_pinned(&f).unwrap();
    app.sync_git_gutters();
    assert_eq!(
        app.editor.git_head_lines.as_deref(),
        Some(&crate::packed_lines::PackedLines::from(&["one", "two"][..])),
        "the committed text of sub/plain.txt is the gutter baseline"
    );

    app.editor.open_pinned(&loose).unwrap();
    app.sync_git_gutters();
    assert_eq!(app.editor.git_head_lines, None);
}

/// `app/` with a submodule `lib` whose checked-out commit moved past the
/// recorded one and whose working tree is dirty, plus a tracked `a.txt`.
fn repo_with_moved_dirty_submodule() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path().join("libsrc");
    let app = tmp.path().join("app");
    for dir in [&lib, &app] {
        std::fs::create_dir_all(dir).unwrap();
        git_init_with_identity(dir);
    }
    std::fs::write(lib.join("lib.txt"), "v1\n").unwrap();
    git_ok(&lib, &["add", "."]);
    git_ok(&lib, &["commit", "-qm", "l1"]);
    std::fs::write(app.join("a.txt"), "one\n").unwrap();
    git_ok(
        &app,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            "../libsrc",
            "lib",
        ],
    );
    git_ok(&app, &["add", "."]);
    git_ok(&app, &["commit", "-qm", "app1"]);
    let inner = app.join("lib");
    git_ok(&inner, &["config", "user.email", "a@b"]);
    git_ok(&inner, &["config", "user.name", "a"]);
    std::fs::write(inner.join("lib.txt"), "v2\n").unwrap();
    git_ok(&inner, &["commit", "-qam", "l2"]);
    std::fs::write(inner.join("lib.txt"), "v2\ndirty\n").unwrap();
    (tmp, app)
}

/// #1235: clicking a changed submodule shows its commit range and dirty diff;
/// discarding an unstaged or staged submodule refuses without modifying it,
/// while a plain tracked sibling still discards normally.
#[test]
fn changed_submodule_shows_diff_and_refuses_discard_while_plain_file_discards() {
    let (_tmp, root) = repo_with_moved_dirty_submodule();
    let inner_head = git_stdout_untrimmed(&root.join("lib"), &["rev-parse", "HEAD"]);
    std::fs::write(root.join("a.txt"), "changed\n").unwrap();
    let mut app = App::new(root.clone()).unwrap();

    app.source_control.entries = vec![crate::git::ChangeEntry {
        path: "lib".into(),
        kind: crate::git::ChangeKind::Modified,
        ..Default::default()
    }];
    app.set_sidebar_view(SidebarView::SourceControl);
    app.open_source_control_entry(0);
    assert!(!app.status.contains("failed"), "status: {}", app.status);
    assert_eq!(
        app.editor.path.as_deref(),
        Some(std::path::Path::new("lib (submodule)"))
    );
    let text = app.editor.lines.join("\n");
    assert!(text.starts_with("Submodule lib "), "{text}");
    assert!(text.contains("> l2"), "the commit it moved to: {text}");
    assert!(
        text.contains("+dirty"),
        "and its uncommitted change: {text}"
    );

    app.pending_discard = Some(PendingDiscard {
        root: root.clone(),
        rel_path: "lib".into(),
        untracked: false,
        staged: false,
    });
    app.confirm_pending_discard();
    assert!(
        !app.status.starts_with("Discarded"),
        "status: {}",
        app.status
    );
    assert!(app.status.contains("submodule"), "status: {}", app.status);
    assert_eq!(
        git_stdout_untrimmed(&root.join("lib"), &["rev-parse", "HEAD"]),
        inner_head
    );
    assert_eq!(
        std::fs::read_to_string(root.join("lib/lib.txt")).unwrap(),
        "v2\ndirty\n"
    );

    app.pending_discard = Some(PendingDiscard {
        root: root.clone(),
        rel_path: "a.txt".into(),
        untracked: false,
        staged: false,
    });
    app.confirm_pending_discard();
    assert_eq!(app.status, "Discarded a.txt");
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "one\n"
    );

    git_ok(&root, &["add", "lib"]);
    let err = crate::git::discard_path(&root, "lib", false, true).unwrap_err();
    assert!(err.contains("submodule"), "{err}");
}

/// The issue's fork setup (#1445): `up` with `main` and `feat`, cloned to
/// `clone` (so `origin`, with its `origin/HEAD`), plus `upstream` pointing
/// at `up` too, and `my/fork`, a remote whose name holds a `/`, carrying a
/// `solo` branch no other remote has.
fn clone_with_two_remotes() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let up = tmp.path().join("up");
    std::fs::create_dir(&up).unwrap();
    git_init(&up);
    git_ok(&up, &["commit", "-q", "--allow-empty", "-m", "i"]);
    git_ok(&up, &["branch", "feat"]);
    let fork = tmp.path().join("fork");
    git_ok(tmp.path(), &["clone", "-q", "up", "fork"]);
    git_ok(&fork, &["branch", "solo"]);
    git_ok(tmp.path(), &["clone", "-q", "up", "clone"]);
    let clone = tmp.path().join("clone");
    git_ok(&clone, &["remote", "add", "upstream", "../up"]);
    git_ok(&clone, &["remote", "add", "my/fork", "../fork"]);
    git_ok(&clone, &["fetch", "-q", "--all"]);
    (tmp, clone)
}

/// Open the Checkout picker on `clone`, type `query` and press Enter.
fn pick_branch(clone: &std::path::Path, query: &str) -> App {
    let mut app = App::new(clone.to_path_buf()).unwrap();
    app.open_branch_picker();
    for c in query.chars() {
        app.handle_branch_picker_key(key(KeyCode::Char(c), KeyModifiers::NONE));
    }
    app.handle_branch_picker_key(key(KeyCode::Enter, KeyModifiers::NONE));
    app
}

/// #1445: the branch picker skips `origin/HEAD` pointers and remote copies of
/// local branches, tracks the exact remote picked when two remotes carry the
/// same branch, splits slash-containing remote names cleanly, and switches
/// plainly to local branches.
#[test]
fn branch_picker_filters_remote_heads_tracks_picked_remote_and_handles_slash_remotes() {
    let (_tmp, clone) = clone_with_two_remotes();
    let mut app = App::new(clone.clone()).unwrap();
    app.open_branch_picker();
    let shown: Vec<String> = app
        .branch_picker
        .as_ref()
        .expect("the picker opens")
        .branches
        .iter()
        .map(|b| b.display.clone())
        .collect();
    assert!(
        !shown.iter().any(|d| d == "origin" || d.ends_with("/HEAD")),
        "{shown:?}"
    );
    assert!(shown.contains(&"origin/feat".to_string()), "{shown:?}");
    assert!(shown.contains(&"upstream/feat".to_string()), "{shown:?}");
    assert!(
        !shown.iter().any(|d| d.ends_with("/main")),
        "local main hides remote copies: {shown:?}"
    );
    drop(app);

    let app = pick_branch(&clone, "upstream/feat");
    assert!(
        app.branch_picker.is_none(),
        "the switch worked: {}",
        app.status
    );
    assert_eq!(git_ok(&clone, &["branch", "--show-current"]), "feat");
    assert_eq!(
        git_ok(&clone, &["rev-parse", "--abbrev-ref", "feat@{upstream}"]),
        "upstream/feat"
    );

    let app = pick_branch(&clone, "my/fork/solo");
    assert!(
        app.branch_picker.is_none(),
        "the switch worked: {}",
        app.status
    );
    assert_eq!(git_ok(&clone, &["branch", "--show-current"]), "solo");
    assert_eq!(
        git_ok(&clone, &["rev-parse", "--abbrev-ref", "solo@{upstream}"]),
        "my/fork/solo"
    );

    let app = pick_branch(&clone, "main");
    assert!(app.branch_picker.is_none(), "{}", app.status);
    assert_eq!(git_ok(&clone, &["branch", "--show-current"]), "main");
}

/// Remote bases stay selectable when their local copies are behind
/// (#988). The checkout picker keeps its separate de-duplication rule.
#[test]
fn branch_picker_merges_the_fetched_upstream_even_with_a_local_copy() {
    use crate::widgets::scm_menu::ScmAction;
    let (tmp, clone) = clone_with_two_remotes();
    let upstream = tmp.path().join("up");
    std::fs::write(upstream.join("teammate.txt"), "from upstream\n").unwrap();
    git_ok(&upstream, &["add", "teammate.txt"]);
    git_ok(&upstream, &["commit", "-m", "teammate"]);
    git_ok(&clone, &["fetch", "origin"]);
    let mut app = App::new(clone.clone()).unwrap();
    for action in [
        ScmAction::Rebase,
        ScmAction::CreateBranchFrom,
        ScmAction::Merge,
    ] {
        app.dispatch_scm_action(action);
        let picker = app.branch_picker.as_ref().unwrap();
        assert_eq!(
            picker.selected_existing_branch().as_deref(),
            Some("origin/main")
        );
        assert!(!picker.branches.iter().any(|b| b.display.ends_with("/HEAD")));
        if action == ScmAction::Merge {
            // A clone running elsewhere puts it off and keeps the choice.
            let (_running, rx) = std::sync::mpsc::channel();
            app.git_net_job = Some((String::from("clone"), clone.clone(), rx));
            app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
                .unwrap();
            assert_eq!(app.status, "Git: clone is still running");
            assert!(app.branch_picker.is_some());
            app.git_net_job = None;
            app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
                .unwrap();
        } else {
            app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
                .unwrap();
        }
    }
    wait_for_git_net(&mut app);
    assert_eq!(
        std::fs::read_to_string(clone.join("teammate.txt")).unwrap(),
        "from upstream\n"
    );
    assert_eq!(
        git_ok(&clone, &["rev-parse", "HEAD"]),
        git_ok(&upstream, &["rev-parse", "HEAD"])
    );
}

/// Selecting a local branch that shares its name with a tag passes
/// `refs/heads/<name>` so Merge, Rebase, and Create Branch From act on the
/// branch rather than resolving to the tag (#988).
#[test]
fn branch_picker_disambiguates_branch_from_same_named_tag() {
    use crate::widgets::scm_menu::ScmAction;
    let (tmp, _) = repo_with_seed("base\n");
    let repo = tmp.path();
    git_ok(repo, &["tag", "release"]);
    git_ok(repo, &["switch", "-c", "release"]);
    std::fs::write(repo.join("release.txt"), "from branch\n").unwrap();
    git_ok(repo, &["add", "release.txt"]);
    git_ok(repo, &["commit", "-m", "release branch commit"]);
    let branch_tip = git_ok(repo, &["rev-parse", "refs/heads/release"]);
    git_ok(repo, &["switch", "main"]);

    let mut app = App::new(repo.to_path_buf()).unwrap();
    app.dispatch_scm_action(ScmAction::Merge);
    let picker = app.branch_picker.as_mut().unwrap();
    for ch in "release".chars() {
        picker.push_char(ch);
    }
    assert_eq!(
        picker.selected_existing_branch().as_deref(),
        Some("release")
    );
    assert_eq!(
        picker.selected_existing_ref().as_deref(),
        Some("refs/heads/release")
    );
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    wait_for_git_net(&mut app);
    assert_eq!(
        std::fs::read_to_string(repo.join("release.txt")).unwrap(),
        "from branch\n"
    );
    assert_eq!(git_ok(repo, &["rev-parse", "HEAD"]), branch_tip);
}

/// A modified file whose tab has unsaved edits, opened from Source Control
/// (#1572): `seed.txt` is `a = 2` on disk against `a = 1` at HEAD, and its
/// open tab reads `# a = 2`.
fn scm_app_with_an_unsaved_modified_file() -> (tempfile::TempDir, std::path::PathBuf, App, usize) {
    let (tmp, f) = repo_with_seed("a = 1\n");
    std::fs::write(&f, "a = 2\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    type_keys(&mut app, "# ");
    assert!(
        app.editor.dirty,
        "staging: the file's tab has unsaved edits"
    );
    assert!(wait_for_changes(&mut app, |a| {
        a.source_control
            .entries
            .iter()
            .any(|e| e.path == "seed.txt")
    }));
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt")
        .unwrap();
    (tmp, f, app, idx)
}

fn diff_tab_count(app: &App) -> usize {
    app.editor.iter_tabs().filter(|e| e.diff.is_some()).count()
}

/// #1572: opening the Source Control diff of an unsaved file shows the unsaved
/// buffer while leaving the dirty tab untouched, reuses the single diff tab,
/// refuses hunk staging until saved, and unlocks hunk staging once saved even
/// when rebuilt rows are identical.
#[test]
fn unsaved_file_scm_diff_shows_buffer_reuses_tab_and_gates_hunk_actions() {
    let (tmp, f, mut app, idx) = scm_app_with_an_unsaved_modified_file();
    app.open_source_control_entry(idx);
    app.open_source_control_entry(idx);
    app.open_source_control_entry(idx);
    assert_eq!(
        diff_tab_count(&app),
        1,
        "every click on the row must land on the one diff tab"
    );
    assert_eq!(app.editor.tab_count(), 2, "the file's tab and its diff");

    let diff = app.editor.diff.as_ref().expect("a diff view is open");
    assert_eq!(diff.left_lines, vec!["a = 1".to_string()], "HEAD on left");
    assert_eq!(
        diff.right_lines,
        vec!["# a = 2".to_string()],
        "right side shows the unsaved buffer, not disk"
    );
    assert!(diff.right_is_unsaved);

    let tab = app
        .editor
        .iter_tabs()
        .find(|e| e.diff.is_none() && e.path.as_deref() == Some(f.as_path()))
        .expect("the file's own tab is still open");
    assert!(tab.dirty, "its unsaved edits are kept");
    assert_eq!(tab.lines[0], "# a = 2");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "a = 2\n");

    app.stage_hunk_at_caret();
    assert_eq!(
        app.status,
        "Save the file first: hunk actions apply to the file on disk"
    );
    assert!(
        git_stdout_untrimmed(tmp.path(), &["diff", "--cached", "--name-only"]).is_empty(),
        "unsaved text must never reach the index"
    );

    // Writing the exact displayed text keeps rows identical while clearing right_is_unsaved.
    std::fs::write(&f, "# a = 2\n").unwrap();
    let touched = std::collections::BTreeSet::from([f]);
    app.refresh_open_diff_views(false, &[], &touched);
    assert!(
        !app.editor.diff.as_ref().unwrap().right_is_unsaved,
        "the saved transition clears the marker even with identical rows"
    );
    app.stage_hunk_at_caret();
    assert_eq!(app.status, "Staged hunk in seed.txt");
}

/// #1572: Source Control diff finds an unsaved copy in an inactive split
/// group, while a clean file's tab is reused directly as the diff and allows
/// hunk staging.
#[test]
fn scm_diff_finds_unsaved_copy_in_inactive_split_and_reuses_clean_tab() {
    let (_tmp, _f, mut app, idx) = scm_app_with_an_unsaved_modified_file();
    app.split_editor();
    assert!(app.editor.dirty, "the split shares the live edits");
    app.open_source_control_entry(idx);
    let diff = app.editor.diff.as_ref().expect("a diff view is open");
    assert_eq!(
        diff.right_lines,
        vec!["# a = 2".to_string()],
        "the unsaved text from the other split, not the disk"
    );
    assert!(diff.right_is_unsaved, "hunk actions must refuse this view");

    let (tmp, f) = repo_with_seed("a = 1\n");
    std::fs::write(&f, "a = 2\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    assert!(wait_for_changes(&mut app, |a| {
        a.source_control
            .entries
            .iter()
            .any(|e| e.path == "seed.txt")
    }));
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt")
        .unwrap();
    app.open_source_control_entry(idx);
    app.open_source_control_entry(idx);
    assert_eq!(app.editor.tab_count(), 1, "the clean tab becomes the diff");
    let diff = app.editor.diff.as_ref().expect("a diff view is open");
    assert_eq!(diff.right_lines, vec!["a = 2".to_string()]);
    app.stage_hunk_at_caret();
    assert_eq!(app.status, "Staged hunk in seed.txt");
}

/// #1610: Copy Permalink, Copy Head Link, and Open on Remote build the
/// expected GitHub line/range URLs and refuse unpushed commits or empty tabs.
#[test]
fn copy_permalink_links_selection_head_remote_and_refuses_unpushed_or_empty() {
    use crate::widgets::command_palette::Command;
    let (mut app, tmp, sha) = app_on_a_pushed_github_file();
    app.editor.selection = Some(crate::widgets::editor::EditorSelection {
        anchor: (1, 0),
        head: (3, 0),
    });
    app.run_command(Command::GitCopyPermalink);
    let want = format!("https://github.com/acme/widgets/blob/{sha}/src/main.rs#L2-L3");
    assert_eq!(app.status, format!("Copied {want}"));
    assert_eq!(
        crate::clipboard::test_clip::mock_read().as_deref(),
        Some(want.as_str())
    );
    app.editor.selection = None;
    app.editor.cursor_row = 3;
    app.run_command(Command::GitCopyHeadLink);
    assert_eq!(
        app.status,
        "Copied https://github.com/acme/widgets/blob/main/src/main.rs#L4"
    );
    app.run_command(Command::GitOpenOnRemote);
    assert_eq!(
        app.status,
        format!("Open https://github.com/acme/widgets/blob/{sha}/src/main.rs#L4")
    );

    let _ = git_succeeds(
        tmp.path(),
        &["update-ref", "-d", "refs/remotes/origin/main"],
    );
    crate::clipboard::test_clip::mock_write("before");
    app.run_command(Command::GitCopyPermalink);
    assert_eq!(
        app.status,
        format!(
            "No link: commit {} is not on origin yet, so the link would not open: push it first",
            &sha[..7]
        )
    );
    assert_eq!(
        crate::clipboard::test_clip::mock_read().as_deref(),
        Some("before")
    );

    let mut empty = App::new(tmp.path().to_path_buf()).unwrap();
    empty.run_command(Command::GitCopyPermalink);
    assert_eq!(empty.status, "Open a file to link to its lines");
}

/// #2629: the Source Control badge counts the same with and without
/// pictures, as VS Code's does: every row of every folder's repository. A
/// partly staged file is two rows (Staged Changes and Changes), and a change
/// in another workspace folder counts too (#161: work pending in a
/// background folder must never be invisible).
#[test]
fn the_source_control_badge_counts_every_row_in_every_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let mk_repo = |name: &str| {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.email", "a@b"],
            vec!["config", "user.name", "a"],
        ] {
            git_ok(&dir, &args);
        }
        std::fs::write(dir.join("f.txt"), "one\n").unwrap();
        git_ok(&dir, &["add", "f.txt"]);
        git_ok(&dir, &["commit", "-q", "-m", "first"]);
        dir
    };
    // Folder A: f.txt partly staged (a staged edit and a later unstaged one).
    let a = mk_repo("repa");
    std::fs::write(a.join("f.txt"), "two\n").unwrap();
    git_ok(&a, &["add", "f.txt"]);
    std::fs::write(a.join("f.txt"), "three\n").unwrap();
    // Folder B: one unstaged edit.
    let b = mk_repo("repb");
    std::fs::write(b.join("f.txt"), "changed\n").unwrap();

    let mut app = App::new(a.clone()).unwrap();
    app.add_workspace_folder(b.clone());
    let b_canon = b.canonicalize().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let _ = app.drain_git_responses();
        app.sync_focus_flags();
        let a_dirty = app.git.status().dirty;
        let b_dirty = app.git_worker_for_root(&b_canon).status().dirty;
        if a_dirty && b_dirty {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "both repositories never reported their changes"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    // With pictures: the count the badge picture is built for.
    app.refresh_activity_badges();
    assert_eq!(
        app.activity_badges[ActivityIcon::SourceControl as usize].count(),
        3,
        "two rows for the partly staged file in A, one for B's edit"
    );

    // Without pictures: the count drawn at the icon's bottom-right corner.
    assert!(!app.overlays.activity.has_images());
    let buf = draw_buffer(&mut app, 120, 40);
    let block = app.sidebar_areas.activity_icons[ActivityIcon::SourceControl];
    let corner = (
        block.x + block.width - 1,
        block.y + block.height.saturating_sub(1),
    );
    assert_eq!(buf[corner].symbol(), "3", "the same count as with pictures");
}

/// #2736: with two folders open, Initialize Repository initializes the folder
/// Source Control shows, transitions the panel into repo state, and never
/// re-runs `git init` when clicking where the button used to sit.
#[test]
fn initialize_repository_targets_shown_folder_and_prevents_reinit() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("repa");
    std::fs::create_dir(&a).unwrap();
    git_ok(&a, &["init", "-q"]);
    std::fs::write(a.join("f.txt"), "x\n").unwrap();
    let b = tmp.path().join("plain");
    std::fs::create_dir(&b).unwrap();
    std::fs::write(b.join("g.txt"), "y\n").unwrap();
    let mut app = App::new(a).unwrap();
    app.add_workspace_folder(b.clone());
    let b = b.canonicalize().unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    app.editor.open_pinned(&b.join("g.txt")).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let _ = app.drain_git_responses();
        let _ = draw_buffer(&mut app, 140, 50);
        if app.active_scm_root == b && app.source_control.last_init_repo_button_area.width > 0 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Source Control never showed the plain folder's card"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let btn = app.source_control.last_init_repo_button_area;
    let (x, y) = (btn.x + btn.width / 2, btn.y + 1);
    left_click(&mut app, x, y);
    assert!(
        b.join(".git").is_dir(),
        "the shown folder became a repository; status: {}",
        app.status
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !app.source_control.status.in_repo {
        let _ = app.drain_git_responses();
        assert!(
            std::time::Instant::now() < deadline,
            "the card stayed after Initialize"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = draw_buffer(&mut app, 140, 50);
    app.status.clear();
    left_click(&mut app, x, y);
    assert!(
        !app.status.starts_with("Initialized"),
        "a click where the button was ran git init again: {}",
        app.status
    );
}

/// Two open folders that are both repositories, with Source Control open
/// on the first and REPOSITORIES drawn: (temp dir, app, first, second).
fn scm_with_two_repositories() -> (
    tempfile::TempDir,
    App,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let tmp = tempfile::tempdir().unwrap();
    let mk_repo = |name: &str| {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        crate::test_git::git_init_with_identity(&dir);
        std::fs::write(dir.join("f.txt"), "x\n").unwrap();
        dir.canonicalize().unwrap()
    };
    let (a, b) = (mk_repo("repa"), mk_repo("repb"));
    let mut app = App::new(a.clone()).unwrap();
    app.add_workspace_folder(b.clone());
    app.set_sidebar_view(SidebarView::SourceControl);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let _ = app.drain_git_responses();
        app.sync_focus_flags();
        draw(&mut app, 120, 40);
        if app.source_control.repo_row_areas.len() == 2 && app.source_control.status.in_repo {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "REPOSITORIES never drew both rows"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    (tmp, app, a, b)
}

/// Source Control open on `app`'s folder, drawn at `w` x `h` until git
/// has answered for it, so the no-repository card has the keys.
fn scm_card_ready(app: &mut App, w: u16, h: u16) {
    app.set_sidebar_view(SidebarView::SourceControl);
    app.sync_focus_flags();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let _ = app.drain_git_responses();
        draw(app, w, h);
        if app.source_control.status_known {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "git never answered for the folder"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    draw(app, w, h);
}

/// #871 step 5b / #161: REPOSITORIES is the first Tab stop, moves its focused
/// selection band with the keyboard cursor, switches and pins on Enter/Space
/// or row click, and hands focus back when clicking the message input.
#[test]
fn repositories_rows_keyboard_selection_band_and_click_focus() {
    let (_tmp, mut app, a, b) = scm_with_two_repositories();
    let rows = app.source_control.repo_row_areas.clone();
    let bg = |app: &mut App, row: usize| {
        let buf = draw_buffer(app, 120, 40);
        let r = rows[row].0;
        buf[(r.x + r.width / 2, r.y)].bg
    };
    let shown_unkeyed = bg(&mut app, 0);
    let other_unkeyed = bg(&mut app, 1);
    assert_ne!(shown_unkeyed, other_unkeyed, "the shown row has the band");

    assert_eq!(app.source_control.keys, KeyStop::Message);
    press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(app.source_control.keys, KeyStop::Repositories);
    assert_eq!(app.active_scm_root, a);
    assert_eq!(app.source_control.repo_cursor, 0, "on the shown row");
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.source_control.repo_cursor, 1);

    let shown_keyed = bg(&mut app, 0);
    let cursor_keyed = bg(&mut app, 1);
    assert_eq!(shown_keyed, other_unkeyed, "the band left the shown row");
    assert_ne!(cursor_keyed, shown_unkeyed, "keyed band wears the focus");
    assert_ne!(cursor_keyed, other_unkeyed, "keyboard's row has the band");

    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.source_control.repo_cursor, 1, "stops at the last row");
    assert_eq!(app.active_scm_root, a, "moving shows nothing yet");
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.active_scm_root, b, "Enter shows the row's repository");
    assert_eq!(app.scm_pin.as_ref(), Some(&b), "pinned, as a click pins");
    assert_eq!(app.source_control.keys, KeyStop::Repositories);
    press(&mut app, KeyCode::Home, KeyModifiers::NONE);
    assert_eq!(app.source_control.repo_cursor, 0);
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert_eq!(app.active_scm_root, a, "Space shows it too");
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::Message);
    // Round the other way: from COMMITS, Tab comes back to REPOSITORIES.
    press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
    press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(app.source_control.keys, KeyStop::Commits);
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::Repositories);

    let (rect, root) = app.source_control.repo_row_areas[1].clone();
    assert_eq!(root, b);
    left_click(&mut app, rect.x + 2, rect.y);
    let _ = app.drain_git_responses();
    assert_eq!(app.active_scm_root, b);
    assert_eq!(app.scm_pin.as_deref(), Some(b.as_path()));
    assert_eq!(app.source_control.keys, KeyStop::Repositories);
    assert_eq!(app.source_control.repo_cursor, 1);
    draw(&mut app, 120, 40);
    let input = app.source_control.last_input_area;
    left_click(&mut app, input.x + 2, input.y + 1);
    assert_eq!(app.source_control.keys, KeyStop::Message);
}

/// #871 step 5b: the no-repository card waits for git to answer before taking
/// keys, lifts its keyed button while focused on surfaces and plain themes,
/// offers Initialize when no subfolder repos exist, and hands keys to the
/// message box once initialized.
#[test]
fn no_repo_card_waits_for_git_lifts_keyed_button_and_inits_on_enter() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("plain_dir")).unwrap();
    std::fs::write(tmp.path().join("a.txt"), "x\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    app.sync_focus_flags();
    draw(&mut app, 120, 40);
    assert!(!app.source_control.status_known);
    assert_eq!(app.source_control.keys, KeyStop::Message);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        !tmp.path().join(".git").exists(),
        "Enter before git answered ran git init"
    );
    // Enter 现在只在消息框换行；卡片出现前隐藏的消息框不该留下这次换行。
    app.source_control.clear_message();

    scm_card_ready(&mut app, 140, 50);
    assert!(app.source_control.nested_repos.is_empty());
    assert!(app.source_control.last_init_repo_button_area.width > 0);
    assert_eq!(app.source_control.keys, KeyStop::Card);
    assert_eq!(
        app.source_control.keyed_card_button(),
        Some(crate::widgets::source_control::CardButton::Initialize)
    );
    press(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    assert_eq!(app.source_control.message, "", "no hidden message box");
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::Card, "the only stop");
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(tmp.path().join(".git").is_dir(), "status: {}", app.status);
    assert!(wait_for_changes(&mut app, |a| a
        .source_control
        .status
        .in_repo));
    assert_eq!(app.source_control.keys, KeyStop::Message);

    for theme in [crate::theme::Theme::LOCH, crate::theme::Theme::DARK_BLUE] {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.apply_theme_visuals(theme);
        scm_card_ready(&mut app, 120, 40);
        let buf = draw_buffer(&mut app, 120, 40);
        let b = app.source_control.last_init_repo_button_area;
        let keyed = buf[(b.x + 1, b.y + 1)].bg;
        app.focus_pane(Pane::Editor);
        app.sync_focus_flags();
        let buf = draw_buffer(&mut app, 120, 40);
        let unkeyed = buf[(b.x + 1, b.y + 1)].bg;
        assert_ne!(keyed, unkeyed, "{theme:?}: the keys show on the button");
    }
}

/// #1227 / #871 step 5b: subfolder repos replace Initialize with Open buttons
/// (skipping hidden folders), Tab/arrows walk the buttons, and Enter or click
/// opens the chosen repository.
#[test]
fn nested_repos_card_lists_skips_hidden_walks_buttons_and_opens() {
    let (tmp, _) = nested_repo_1227();
    std::fs::create_dir(tmp.path().join("plain_dir")).unwrap();
    std::fs::create_dir_all(tmp.path().join(".hidden/.git")).unwrap();
    let other = tmp.path().join("zother");
    std::fs::create_dir(&other).unwrap();
    git_init_with_identity(&other);
    let sub_canon = tmp.path().join("sub").canonicalize().unwrap();
    let other_canon = other.canonicalize().unwrap();

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    scm_card_ready(&mut app, 140, 50);
    assert_eq!(
        app.source_control.nested_repos,
        vec![
            (String::from("sub/"), sub_canon.clone()),
            (String::from("zother/"), other_canon.clone()),
        ],
        "hidden and plain folders are skipped"
    );
    assert_eq!(
        app.source_control.last_init_repo_button_area,
        Rect::default()
    );
    assert_eq!(app.source_control.nested_repo_button_areas.len(), 2);
    assert_eq!(app.source_control.keys, KeyStop::Card);
    assert_eq!(app.source_control.card_button, 0);
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.card_button, 1);
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.card_button, 0, "round again");
    press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(app.source_control.card_button, 1, "from the last");
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.source_control.card_button, 0);
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.workspace_root(), other_canon.as_path());

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    scm_card_ready(&mut app, 140, 50);
    let (btn, _) = app.source_control.nested_repo_button_areas[0].clone();
    left_click(&mut app, btn.x + btn.width / 2, btn.y + 1);
    assert_eq!(app.workspace_root(), sub_canon.as_path());
}

/// #871: screen reader mode announces selected Source Control changes, picked
/// or collapsed COMMITS rows, REPOSITORIES rows, and the no-repository card.
#[test]
fn source_control_screen_reader_announcements_cover_changes_commits_repos_and_card() {
    use crate::git::{ChangeEntry, ChangeKind};
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.focus = Pane::Tree;
    app.sidebar_view = SidebarView::SourceControl;
    let change = |path: &str, kind| ChangeEntry {
        path: path.into(),
        old_path: None,
        kind,
        additions: 1,
        deletions: 0,
    };
    app.source_control.entries = vec![
        change("app.py", ChangeKind::Modified),
        change("new.py", ChangeKind::StagedAdded),
    ];
    app.source_control.selected_change = None;
    let snap = app.a11y_snapshot();
    assert_eq!(snap.focus, "Source Control, 2 changes");
    assert_eq!(snap.item, None, "nothing selected, nothing read");
    app.source_control.selected_change = Some(1);
    assert_eq!(
        app.a11y_snapshot().item.as_deref(),
        Some("new.py, added, staged")
    );
    app.source_control.selected_change = Some(0);
    assert_eq!(
        app.a11y_snapshot().item.as_deref(),
        Some("app.py, modified")
    );

    let (_tmp, mut app) = scm_with_history(3);
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    let read = |app: &App| {
        let snap = app.a11y_snapshot();
        (snap.focus, snap.item)
    };
    let picked = |app: &App| {
        let c = app.commit_graph.selected_commit().unwrap();
        format!("{}, by {}, {}", c.summary, c.author, c.short_hash)
    };
    let (focus, item) = read(&app);
    assert_eq!(focus, "Source Control, Commits, 3 commits");
    assert_eq!(
        item.as_deref(),
        Some("working tree"),
        "COMMITS 第一行固定 working tree，默认选中并播报它"
    );
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    let (_, item) = read(&app);
    assert_eq!(item, Some(picked(&app)));
    assert!(item.unwrap().starts_with("change 2, by "));
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    let (_, item) = read(&app);
    assert!(item.as_deref().unwrap().starts_with("change 1, by "));
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(
        read(&app),
        (String::from("Source Control, Commits, collapsed"), None)
    );

    let (_tmp, mut app, _, _) = scm_with_two_repositories();
    press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
    let (focus, item) = app.source_control_a11y();
    assert_eq!(focus, "Source Control, Repositories, 2 repositories");
    let item = item.unwrap();
    assert!(
        item.starts_with("repa, ") && item.ends_with(", selected"),
        "{item}"
    );

    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    scm_card_ready(&mut app, 120, 40);
    assert_eq!(
        app.source_control_a11y(),
        (
            String::from("Source Control, No repository detected"),
            Some(String::from("Initialize Repository, button"))
        )
    );
}

/// #871: Git: Initialize Repository from the palette refuses inside an
/// existing repository, inside a subfolder of a repository (even before
/// status arrives), and in a folder whose subfolders already hold repositories.
#[test]
fn initialize_repository_palette_guards_existing_nested_and_parent_repos() {
    use crate::command_registry::Command;
    let (_tmp, mut app) = scm_with_history(1);
    app.run_command(Command::GitInitializeRepository);
    assert!(
        app.status.ends_with("is already in a Git repository"),
        "{}",
        app.status
    );

    let tmp = make_committed_repo();
    let sub = tmp.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let mut app = App::new(sub.clone()).unwrap();
    assert!(!app.source_control.status_known, "git has not answered yet");
    app.run_command(Command::GitInitializeRepository);
    assert!(!sub.join(".git").exists(), "status: {}", app.status);
    assert!(
        app.status.ends_with("is already in a Git repository"),
        "{}",
        app.status
    );

    let (tmp, _) = nested_repo_1227();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.run_command(Command::GitInitializeRepository);
    assert!(!tmp.path().join(".git").exists(), "status: {}", app.status);
    assert!(app.status.contains("subfolders"), "{}", app.status);
}

/// A normalized match with an insertion and a deletion can add a display
/// row. A later selection must still stage only the file line shown (#1014).
#[test]
fn scm_diff_selection_after_whitespace_realignment_stages_the_shown_line() {
    use crate::widgets::diff::{DiffSide, DiffWhitespace};
    let (tmp, f) = repo_with_seed("a\nb\nc\nkeep\nlater\nlast\n");
    let root = tmp.path();
    std::fs::write(&f, "wrap\n  a\n  b\nkeep\nLATER\nLAST\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    assert!(wait_for_changes(&mut app, |a| a
        .source_control
        .entries
        .iter()
        .any(|e| e.path == "seed.txt")));
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt")
        .unwrap();
    app.open_source_control_entry(idx);
    let diff = app.editor.diff.as_mut().unwrap();
    diff.set_whitespace_mode(DiffWhitespace::Leading);
    assert_eq!(diff.total_rows(), 7);
    assert!(
        diff.raw_selection(0, 0).is_err(),
        "a split raw replacement needs an explicit choice"
    );
    diff.start_selection(DiffSide::Right, 5, 0);
    diff.extend_selection_to(5, 5);
    app.stage_hunk_at_caret();
    assert_eq!(app.status, "Staged selected lines in seed.txt");
    assert_eq!(
        git_stdout_untrimmed(root, &["show", ":0:seed.txt"]),
        "a\nb\nc\nkeep\nLATER\nlast\n"
    );
}

/// #1090: after staging part of a hunk via Stage Selected Ranges, both `U`
/// (unstage the staged portion) and `S` (stage the remaining unstaged portion)
/// on that hunk — and selected-line unstaging against a partially staged index
/// — must succeed instead of failing with "patch does not apply".
#[test]
fn partially_staged_hunk_supports_stage_and_unstage_hunk_and_selection() {
    let (tmp, f) = repo_with_seed("alpha\nbeta\ngamma\ndelta\nepsilon\n");
    let root = tmp.path();
    std::fs::write(&f, "alpha\nBETA\nGAMMA\nDELTA\nepsilon\n").unwrap();

    let mut app = App::new(root.to_path_buf()).unwrap();
    assert!(wait_for_changes(&mut app, |a| {
        a.source_control
            .entries
            .iter()
            .any(|e| e.path == "seed.txt")
    }));
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt")
        .unwrap();
    app.open_source_control_entry(idx);

    // 1. Select only the GAMMA row (row 2) and stage it.
    {
        let diff = app.editor.diff.as_mut().expect("diff tab open");
        diff.start_selection(crate::widgets::diff::DiffSide::Right, 2, 0);
        diff.extend_selection_to(2, 5);
    }
    app.stage_hunk_at_caret();
    assert_eq!(app.status, "Staged selected lines in seed.txt");
    assert_eq!(
        git_stdout_untrimmed(root, &["show", ":0:seed.txt"]),
        "alpha\nbeta\nGAMMA\ndelta\nepsilon\n"
    );

    // 2. Click inside the same hunk (row 1, zero-area selection) and press U:
    // unstages the staged GAMMA portion cleanly.
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.start_selection(crate::widgets::diff::DiffSide::Right, 1, 0);
    }
    app.unstage_hunk_at_caret();
    assert_eq!(app.status, "Unstaged hunk in seed.txt");
    assert_eq!(
        git_stdout_untrimmed(root, &["show", ":0:seed.txt"]),
        "alpha\nbeta\ngamma\ndelta\nepsilon\n",
        "U on partially staged hunk must unstage the staged portion"
    );

    // 3. Stage GAMMA again, then click row 2 (zero-area) and press S:
    // stages the remaining BETA and DELTA lines cleanly.
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.start_selection(crate::widgets::diff::DiffSide::Right, 2, 0);
        diff.extend_selection_to(2, 5);
    }
    app.stage_hunk_at_caret();
    assert_eq!(
        git_stdout_untrimmed(root, &["show", ":0:seed.txt"]),
        "alpha\nbeta\nGAMMA\ndelta\nepsilon\n"
    );
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.start_selection(crate::widgets::diff::DiffSide::Right, 2, 0);
    }
    app.stage_hunk_at_caret();
    assert_eq!(app.status, "Staged hunk in seed.txt");
    assert_eq!(
        git_stdout_untrimmed(root, &["show", ":0:seed.txt"]),
        "alpha\nBETA\nGAMMA\nDELTA\nepsilon\n",
        "S on partially staged hunk must stage the remaining lines"
    );

    // 4. Select only GAMMA when BETA+GAMMA+DELTA are all staged, and press U:
    // unstages only GAMMA while leaving BETA and DELTA staged.
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.start_selection(crate::widgets::diff::DiffSide::Right, 2, 0);
        diff.extend_selection_to(2, 5);
    }
    app.unstage_hunk_at_caret();
    assert_eq!(app.status, "Unstaged selected lines in seed.txt");
    assert_eq!(
        git_stdout_untrimmed(root, &["show", ":0:seed.txt"]),
        "alpha\nBETA\ngamma\nDELTA\nepsilon\n",
        "U on selected line must unstage only that line even with neighbouring staged edits"
    );
}

/// Open `seed.txt`'s Source Control diff in `root` and put the caret on
/// its first hunk.
fn open_seed_diff(root: &std::path::Path) -> App {
    let mut app = App::new(root.to_path_buf()).unwrap();
    assert!(wait_for_changes(&mut app, |a| {
        a.source_control
            .entries
            .iter()
            .any(|e| e.path == "seed.txt")
    }));
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt")
        .unwrap();
    app.open_source_control_entry(idx);
    assert!(app.editor.diff.is_some(), "diff tab open");
    app
}

/// #1090 review: S on a diff drawn before the file changed on disk is
/// refused and redraws the diff, rather than staging the new text in the
/// place of what the reader saw; S on the redrawn diff then stages it.
#[test]
fn stage_hunk_refuses_a_view_older_than_the_file() {
    let (tmp, f) = repo_with_seed("alpha\nbeta\ngamma\n");
    let root = tmp.path();
    std::fs::write(&f, "alpha\nBETA\ngamma\n").unwrap();
    let mut app = open_seed_diff(root);
    std::fs::write(&f, "alpha\nYYYY\ngamma\n").unwrap();
    app.stage_hunk_at_caret();
    assert_eq!(app.status, crate::git::REFUSE_STALE);
    assert_eq!(
        git_stdout_untrimmed(root, &["show", ":0:seed.txt"]),
        "alpha\nbeta\ngamma\n",
        "nothing may reach the index"
    );
    let diff = app.editor.diff.as_ref().unwrap();
    assert!(
        diff.shows("alpha\nbeta\ngamma\n", "alpha\nYYYY\ngamma\n"),
        "the refusal redraws the view: {:?}",
        diff.right_lines
    );
    app.stage_hunk_at_caret();
    assert_eq!(app.status, "Staged hunk in seed.txt");
    assert_eq!(
        git_stdout_untrimmed(root, &["show", ":0:seed.txt"]),
        "alpha\nYYYY\ngamma\n"
    );
}

/// #1090 review: U on a diff drawn before HEAD moved is refused. Here a
/// commit made elsewhere records `BETA` and stages `Y` while the view still
/// shows `beta -> BETA`; unstaging off the old rows would drop `Y`.
#[test]
fn unstage_hunk_refuses_a_view_older_than_head() {
    let (tmp, f) = repo_with_seed("alpha\nbeta\ngamma\n");
    let root = tmp.path();
    std::fs::write(&f, "alpha\nBETA\ngamma\n").unwrap();
    let mut app = open_seed_diff(root);
    git_ok(root, &["commit", "-qam", "beta"]);
    std::fs::write(&f, "alpha\nY\ngamma\n").unwrap();
    git_ok(root, &["add", "seed.txt"]);
    std::fs::write(&f, "alpha\nBETA\ngamma\n").unwrap();
    app.unstage_hunk_at_caret();
    assert_eq!(app.status, crate::git::REFUSE_STALE);
    assert_eq!(
        git_stdout_untrimmed(root, &["show", ":0:seed.txt"]),
        "alpha\nY\ngamma\n",
        "the staged Y stays"
    );
}

/// The seam's `→` revert-block button in a Source Control working-tree diff
/// reverts only the hunk its cell belongs to: the left side's content
/// replaces that hunk's right side immediately, with no confirm dialog,
/// leaving every other hunk untouched. Hovering the button names
/// `Revert hunk (Alt+Right)`.
#[test]
fn seam_revert_button_reverts_only_the_clicked_hunk() {
    use crossterm::event::MouseButton;

    let original: String = (0..12).map(|i| format!("line {i}\n")).collect();
    let (tmp, f) = repo_with_seed(&original);
    let root = tmp.path();
    std::fs::write(
        &f,
        original
            .replacen("line 1\n", "EDITED ONE\n", 1)
            .replacen("line 10\n", "EDITED TEN\n", 1),
    )
    .unwrap();
    let mut app = open_seed_diff(root);
    app.focus_pane(Pane::Editor);
    {
        let diff = app.editor.diff.as_ref().expect("a diff tab");
        assert!(
            diff.left_is_git_head,
            "the Source Control diff is HEAD-vs-worktree"
        );
        assert_eq!(diff.hunk_starts().len(), 2);
    }

    draw(&mut app, 140, 40);
    let mut buttons = app.editor.diff_revert_buttons.clone();
    assert_eq!(buttons.len(), 2, "one → button per visible hunk");
    assert!(
        app.editor.diff_overwrite_left_buttons.is_empty(),
        "a HEAD-vs-working diff's left side is not writable"
    );
    buttons.sort_by_key(|&(rect, _)| rect.y);
    for &(rect, _) in &buttons {
        assert_eq!(
            app.ui_tooltip_at(rect.x, rect.y),
            Some("Revert hunk (Alt+Right)")
        );
    }

    // Click the lower hunk's button: only its change reverts, immediately
    // with no confirm dialog.
    let (rect, row) = buttons[1];
    assert!(row > buttons[0].1);
    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::Down(MouseButton::Left),
        rect.x,
        rect.y,
    ));
    assert!(
        app.status.contains("Reverted hunk"),
        "the seam button must apply immediately: {}",
        app.status
    );
    let disk = std::fs::read_to_string(&f).unwrap();
    assert_eq!(
        disk,
        original.replacen("line 1\n", "EDITED ONE\n", 1),
        "only the clicked hunk is overwritten from the left side"
    );
    // The refreshed diff keeps the untouched hunk's button only.
    draw(&mut app, 140, 40);
    assert_eq!(app.editor.diff_revert_buttons.len(), 1);
    let (rest, _) = app.editor.diff_revert_buttons[0];
    assert_eq!(
        app.ui_tooltip_at(rest.x, rest.y),
        Some("Revert hunk (Alt+Right)")
    );
}

/// The Source Control message area and COMMITS graph resize by dragging
/// their split grips: the divider under the message box sets the box's
/// visible rows (one to the layout's available maximum, which can exceed
/// `MESSAGE_MAX_ROWS`), the COMMITS top border sets the graph's docked height
/// with the change list above taking the rest, both clamp inside the panel,
/// and a collapsed COMMITS ignores its border drag.
#[test]
fn source_control_resizes_message_box_and_commits_by_dragging_split_grips() {
    use crate::widgets::source_control::{
        MESSAGE_DEFAULT_ROWS, MESSAGE_MAX_ROWS, MESSAGE_MIN_ROWS, SCM_STRIP_MIN_HEIGHT,
    };
    use crossterm::event::{MouseButton, MouseEventKind};

    let (_tmp, mut app) = scm_with_history(12);
    app.sync_focus_flags();
    draw(&mut app, 120, 40);

    // Defaults: three text rows, the divider right under the Commit button,
    // and the change list right below the divider.
    assert_eq!(app.source_control.message_rows, None);
    let input = app.source_control.last_input_area;
    assert_eq!(input.height, MESSAGE_DEFAULT_ROWS + 2);
    let divider = app.source_control.last_message_splitter;
    let button = app.source_control.last_button_area;
    assert_eq!(divider.y, button.y + button.height);
    assert_eq!(app.source_control.last_list_area.y, divider.y + 1);

    // A multi-line message grows the box before any drag. Starting the drag
    // from what the box shows makes the first row of movement follow the
    // pointer instead of eating the message's line surplus first.
    app.source_control.insert_str("one\ntwo\nthree\nfour");
    draw(&mut app, 120, 40);
    assert_eq!(app.source_control.last_input_area.height, 4 + 2);
    let divider = app.source_control.last_message_splitter;
    let x = divider.x + 4;
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), x, divider.y));
    assert!(matches!(
        app.gesture,
        Some(Gesture::Splitter(SplitterDrag::ScmMessage { .. }))
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        x,
        divider.y + 1,
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        x,
        divider.y + 1,
    ));
    assert!(app.gesture.is_none());
    assert_eq!(app.source_control.message_rows, Some(5));
    draw(&mut app, 120, 40);
    assert_eq!(
        app.source_control.last_input_area.height,
        5 + 2,
        "the box follows the pointer by one row from a multi-line message"
    );

    // Drag the divider down past the old six-row cap: it follows the pointer
    // until the layout's real maximum (still leaving room for the Commit
    // button and change list), and the change list moves down too.
    let divider = app.source_control.last_message_splitter;
    let list_top = app.source_control.last_list_area.y;
    let max_rows = app.source_control.max_message_rows;
    assert!(
        max_rows > MESSAGE_MAX_ROWS as u16,
        "there is room to drag past the automatic six-row cap: {max_rows}"
    );
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), x, divider.y));
    let down = divider.y + 10;
    app.handle_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), x, down));
    app.handle_mouse(mouse(MouseEventKind::Up(MouseButton::Left), x, down));
    let want_rows = (5 + 10).min(max_rows);
    assert!(
        want_rows > MESSAGE_MAX_ROWS as u16,
        "the drag target exceeds the old six-row cap: {want_rows}"
    );
    assert_eq!(app.source_control.message_rows, Some(want_rows));
    draw(&mut app, 120, 40);
    assert_eq!(
        app.source_control.last_input_area.height,
        want_rows + 2,
        "the dragged box keeps its full height above the change list"
    );
    assert!(
        app.source_control.last_list_area.y > list_top,
        "the change list moves down with the grown message box"
    );

    // Drag it back up past the top: clamps at one text row even though the
    // message still has four lines (the box scrolls).
    let divider = app.source_control.last_message_splitter;
    let up = divider.y.saturating_sub(20);
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), x, divider.y));
    app.handle_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), x, up));
    app.handle_mouse(mouse(MouseEventKind::Up(MouseButton::Left), x, up));
    assert_eq!(app.source_control.message_rows, Some(MESSAGE_MIN_ROWS));
    draw(&mut app, 120, 40);
    assert_eq!(
        app.source_control.last_input_area.height,
        MESSAGE_MIN_ROWS + 2
    );
    assert_eq!(
        app.source_control.last_list_area.y,
        app.source_control.last_message_splitter.y + 1
    );

    // COMMITS: dragging its top border down shrinks the graph and grows the
    // change list; the list's top stays put.
    let side = app.last_sidebar_area.expect("side bar drawn");
    let bottom = side.y + side.height;
    let graph = app.commit_graph.last_area;
    let list_top = app.source_control.last_list_area.y;
    let list_h = app.source_control.last_list_area.height;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        graph.x + 4,
        graph.y,
    ));
    assert!(matches!(
        app.gesture,
        Some(Gesture::Splitter(SplitterDrag::ScmCommits))
    ));
    let target = graph.y + 6;
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        graph.x + 4,
        target,
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        graph.x + 4,
        target,
    ));
    let max_graph = side.height.saturating_sub(SCM_STRIP_MIN_HEIGHT);
    let want_pinned = (bottom - target).clamp(2, max_graph);
    assert_eq!(app.commit_graph.pinned_height, Some(want_pinned));
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.y, bottom - want_pinned);
    assert_eq!(app.source_control.last_list_area.y, list_top);
    assert!(app.source_control.last_list_area.height > list_h);

    // Drag it to the very top: the Source Control strip keeps its minimum.
    let graph = app.commit_graph.last_area;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        graph.x + 4,
        graph.y,
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        graph.x + 4,
        side.y,
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        graph.x + 4,
        side.y,
    ));
    assert_eq!(
        app.commit_graph.pinned_height,
        Some(side.height.saturating_sub(SCM_STRIP_MIN_HEIGHT))
    );
    draw(&mut app, 120, 40);
    assert_eq!(
        app.commit_graph.last_area.height,
        side.height - SCM_STRIP_MIN_HEIGHT
    );

    // Drag it to the bottom edge: the graph keeps its two-row header floor.
    let graph = app.commit_graph.last_area;
    let bottom_row = side.y + side.height - 1;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        graph.x + 4,
        graph.y,
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        graph.x + 4,
        bottom_row,
    ));
    app.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        graph.x + 4,
        bottom_row,
    ));
    assert_eq!(app.commit_graph.pinned_height, Some(2));
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.height, 2);
    assert_eq!(
        app.source_control.last_list_area.y,
        app.source_control.last_message_splitter.y + 1,
        "the change list is back in view"
    );

    // A collapsed COMMITS does not grab its top border for a resize drag.
    app.commit_graph.collapsed = true;
    draw(&mut app, 120, 40);
    let graph = app.commit_graph.last_area;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        graph.x + 4,
        graph.y,
    ));
    assert!(
        app.gesture.is_none(),
        "collapsed COMMITS border is not a grip"
    );
    app.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        graph.x + 4,
        graph.y,
    ));

    // Leaving Source Control leaves the old divider rect un-grabbable.
    app.set_sidebar_view(SidebarView::Search);
    draw(&mut app, 120, 40);
    let stale = app.source_control.last_message_splitter;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        stale.x + 4,
        stale.y,
    ));
    assert!(
        !matches!(
            app.gesture,
            Some(Gesture::Splitter(SplitterDrag::ScmMessage { .. }))
        ),
        "a stale divider rect must not grab clicks in another view"
    );
    app.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        stale.x + 4,
        stale.y,
    ));
}

/// Source Control with two rows under Changes and Untracked and a loaded
/// commit graph, drawn once: the starting point for the folding tests.
fn scm_ready_with_changes() -> (tempfile::TempDir, App) {
    let (tmp, mut app) = scm_with_two_changes();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !app.commit_graph.is_loaded() {
        app.sync_explorer_panels();
        assert!(std::time::Instant::now() < deadline, "COMMITS loads");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    draw(&mut app, 120, 40);
    (tmp, app)
}

/// The row a change-list section header is drawn on.
fn scm_section_header_row(app: &App, section: crate::git::ChangeSection) -> Option<u16> {
    let list = app.source_control.last_list_area;
    (list.y..list.y + list.height)
        .find(|&y| app.source_control.section_header_at_y(y) == Some(section))
}

/// Clicking a change-list section header folds its rows away and pins the
/// header to the bottom of the list (right above COMMITS); the released rows
/// stay in the list area above instead of resizing or moving COMMITS.
/// Clicking the pinned header again (or another section's header) restores
/// the open order without touching the graph.
#[test]
fn source_control_sections_fold_pin_headers_to_bottom_without_resizing_commits() {
    use crate::git::ChangeSection;

    let (_tmp, mut app) = scm_ready_with_changes();
    let scm_h = app.source_control.last_area.height;
    let graph_y = app.commit_graph.last_area.y;
    let graph_h = app.commit_graph.last_area.height;
    let list = app.source_control.last_list_area;
    let list_top = list.y;
    let list_bottom = list.y + list.height - 1;
    let seed = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt")
        .unwrap();
    let scratch = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "scratch.txt")
        .unwrap();
    assert_eq!(
        app.source_control.entries[seed].kind.section(),
        ChangeSection::Changes
    );
    assert_eq!(
        app.source_control.entries[scratch].kind.section(),
        ChangeSection::Untracked
    );

    let x = app.source_control.last_list_area.x + 2;
    let changes_y =
        scm_section_header_row(&app, ChangeSection::Changes).expect("CHANGES header drawn");
    let untracked_y =
        scm_section_header_row(&app, ChangeSection::Untracked).expect("UNTRACKED header drawn");
    assert_eq!(
        untracked_y,
        changes_y + 2,
        "CHANGES header, the seed row, then UNTRACKED"
    );

    // Click CHANGES: its row leaves and the header pins to the list bottom;
    // UNTRACKED and its entry stay at the top and COMMITS is untouched.
    left_click(&mut app, x, changes_y);
    assert_eq!(app.source_control.keys, KeyStop::List);
    assert!(app.source_control.section_collapsed(ChangeSection::Changes));
    assert!(!app.source_control.entry_visible(seed));
    assert!(app.source_control.entry_visible(scratch));
    draw(&mut app, 120, 40);
    assert_eq!(app.source_control.last_area.height, scm_h);
    assert_eq!(app.commit_graph.last_area.y, graph_y);
    assert_eq!(app.commit_graph.last_area.height, graph_h);
    assert_eq!(app.source_control.last_list_area.y, list_top);
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Changes),
        Some(list_bottom),
        "the folded CHANGES header pins to the list bottom, right above COMMITS"
    );
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Untracked),
        Some(list_top),
        "the open UNTRACKED section keeps the top of the list"
    );
    assert_eq!(
        app.source_control.entry_at_y(list_top + 1),
        Some(scratch),
        "the open UNTRACKED entry follows its header at the top"
    );

    // Fold UNTRACKED too: both headers stack at the bottom in section order,
    // leaving the rows above to COMMIT; the graph still does not change.
    let untracked_y =
        scm_section_header_row(&app, ChangeSection::Untracked).expect("UNTRACKED header drawn");
    left_click(&mut app, x, untracked_y);
    assert!(
        app.source_control
            .section_collapsed(ChangeSection::Untracked)
    );
    assert!(!app.source_control.entry_visible(scratch));
    draw(&mut app, 120, 40);
    assert_eq!(app.source_control.last_area.height, scm_h);
    assert_eq!(app.commit_graph.last_area.y, graph_y);
    assert_eq!(app.commit_graph.last_area.height, graph_h);
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Changes),
        Some(list_bottom - 1)
    );
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Untracked),
        Some(list_bottom)
    );

    // Clicking the pinned CHANGES header unfolds it: its rows return at the
    // top and the folded UNTRACKED header stays pinned at the bottom.
    let changes_y =
        scm_section_header_row(&app, ChangeSection::Changes).expect("folded CHANGES header drawn");
    left_click(&mut app, x, changes_y);
    assert!(!app.source_control.section_collapsed(ChangeSection::Changes));
    assert!(app.source_control.entry_visible(seed));
    draw(&mut app, 120, 40);
    assert_eq!(app.source_control.last_area.height, scm_h);
    assert_eq!(app.commit_graph.last_area.y, graph_y);
    assert_eq!(app.commit_graph.last_area.height, graph_h);
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Changes),
        Some(list_top)
    );
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Untracked),
        Some(list_bottom)
    );

    // Unfolding UNTRACKED from its pinned row restores the starting layout.
    let untracked_y = scm_section_header_row(&app, ChangeSection::Untracked)
        .expect("folded UNTRACKED header drawn");
    left_click(&mut app, x, untracked_y);
    draw(&mut app, 120, 40);
    assert_eq!(app.source_control.last_area.height, scm_h);
    assert_eq!(app.commit_graph.last_area.y, graph_y);
    assert_eq!(app.commit_graph.last_area.height, graph_h);
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Changes),
        Some(list_top)
    );
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Untracked),
        Some(list_top + 2)
    );
}

/// Clicking the commit composer's COMMIT header folds the message box and
/// Commit row: the list follows the header and takes the seven freed rows,
/// COMMITS stays docked at its height, Tab skips the gone Message stop, and
/// unfolding lands in the box again. The palette command does the same from
/// another view.
#[test]
fn source_control_commit_header_click_folds_composer_and_tab_skips_message() {
    use crate::widgets::command_palette::Command;

    let (_tmp, mut app) = scm_ready_with_changes();
    let header = app.source_control.commit_header_area;
    assert!(header.width > 10 && header.height == 1);
    let input = app.source_control.last_input_area;
    let splitter_y = app.source_control.last_message_splitter.y;
    let graph_y = app.commit_graph.last_area.y;
    let graph_h = app.commit_graph.last_area.height;
    let scm_h = app.source_control.last_area.height;
    let list_h = app.source_control.last_list_area.height;
    assert_eq!(header.y, app.source_control.last_branch_area.y + 1);
    assert_eq!(input.y, header.y + 1);
    assert_eq!(
        app.source_control.last_button_area.y,
        input.y + input.height
    );
    assert_eq!(splitter_y, app.source_control.last_button_area.y + 1);
    assert_eq!(app.source_control.keys, KeyStop::Message);

    // Click COMMIT: the box and Commit row leave; the list follows the header
    // and takes the seven freed rows while COMMITS stays docked.
    left_click(&mut app, header.x + 2, header.y);
    assert!(app.source_control.commit_collapsed);
    assert_eq!(app.source_control.keys, KeyStop::List);
    draw(&mut app, 120, 40);
    assert_eq!(app.source_control.last_input_area, Rect::default());
    assert_eq!(app.source_control.last_button_area, Rect::default());
    assert_eq!(app.source_control.last_message_splitter, Rect::default());
    assert_eq!(app.source_control.commit_header_area, header);
    assert_eq!(app.source_control.last_list_area.y, header.y + 1);
    assert_eq!(app.source_control.last_list_area.height, list_h + 7);
    assert_eq!(app.source_control.last_area.height, scm_h);
    assert_eq!(app.commit_graph.last_area.y, graph_y);
    assert_eq!(app.commit_graph.last_area.height, graph_h);

    // Tab walks List <-> COMMITS only while the composer is folded.
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::Commits);
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::List);
    press(&mut app, KeyCode::BackTab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::Commits);
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::List);

    // Click COMMIT again: the composer returns and takes the keys in its box.
    left_click(&mut app, header.x + 2, header.y);
    assert!(!app.source_control.commit_collapsed);
    assert_eq!(app.source_control.keys, KeyStop::Message);
    draw(&mut app, 120, 40);
    assert_eq!(app.source_control.last_input_area, input);
    assert_eq!(app.source_control.last_message_splitter.y, splitter_y);
    assert_eq!(app.source_control.last_list_area.height, list_h);
    assert_eq!(app.source_control.last_area.height, scm_h);
    assert_eq!(app.commit_graph.last_area.y, graph_y);
    assert_eq!(app.commit_graph.last_area.height, graph_h);

    // The palette command reaches the same fold from another view, opening
    // Source Control first, and lands back in the message box on unfold.
    app.set_sidebar_view(SidebarView::Explorer);
    app.show_tree = false;
    app.run_command(Command::GitToggleCommitBox);
    assert_eq!(app.sidebar_view, SidebarView::SourceControl);
    assert!(app.show_tree);
    assert!(app.source_control.commit_collapsed);
    assert_eq!(app.source_control.keys, KeyStop::List);
    app.run_command(Command::GitToggleCommitBox);
    assert!(!app.source_control.commit_collapsed);
    assert_eq!(app.source_control.keys, KeyStop::Message);
}

/// `B` in Source Control's lists folds and unfolds the commit composer like
/// its header click; the message field keeps `b` for typing, and modified
/// keys and non-repo cards do not toggle.
#[test]
fn source_control_b_key_toggles_composer_in_lists_only() {
    let (_tmp, mut app) = scm_ready_with_changes();
    assert_eq!(app.source_control.keys, KeyStop::Message);
    assert!(!app.source_control.commit_collapsed);

    // The message box keeps plain letters: `b` types into the message.
    press(&mut app, KeyCode::Char('b'), KeyModifiers::NONE);
    assert_eq!(app.source_control.message, "b");
    assert!(!app.source_control.commit_collapsed);
    app.source_control.message.clear();
    app.source_control.message_cursor = 0;

    // Tab into the change list: `b` folds the composer.
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::List);
    press(&mut app, KeyCode::Char('b'), KeyModifiers::NONE);
    assert!(app.source_control.commit_collapsed);
    assert_eq!(app.source_control.keys, KeyStop::List);
    // Shift+B unfolds it and lands in the message box.
    press(&mut app, KeyCode::Char('B'), KeyModifiers::SHIFT);
    assert!(!app.source_control.commit_collapsed);
    assert_eq!(app.source_control.keys, KeyStop::Message);

    // COMMITS also toggles: Tab twice from the message box.
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::Commits);
    press(&mut app, KeyCode::Char('b'), KeyModifiers::NONE);
    assert!(app.source_control.commit_collapsed);
    press(&mut app, KeyCode::Char('b'), KeyModifiers::NONE);
    assert!(!app.source_control.commit_collapsed);
    assert_eq!(app.source_control.keys, KeyStop::Message);

    // Modified/control chords and a no-repository card do not toggle.
    app.handle_source_control_key(key(KeyCode::Char('b'), KeyModifiers::CONTROL));
    assert!(!app.source_control.commit_collapsed);
    app.handle_source_control_key(key(KeyCode::Char('b'), KeyModifiers::ALT));
    assert!(!app.source_control.commit_collapsed);
    app.source_control.status.in_repo = false;
    app.source_control.keys = KeyStop::List;
    app.handle_source_control_key(key(KeyCode::Char('b'), KeyModifiers::NONE));
    assert!(!app.source_control.commit_collapsed);
    assert_eq!(app.source_control.keys, KeyStop::Card);
}

/// With the change list's keys, Left folds the selected row's section and
/// Right unfolds it. A pick left on a folded row opens no diff and runs no
/// stage, unstage, discard or Cmd+S; arrows step to the nearest visible row,
/// and an all-folded list still keeps the keys.
#[test]
fn source_control_list_keys_fold_sections_and_ignore_hidden_rows() {
    use crate::git::ChangeSection;

    let (_tmp, mut app) = scm_ready_with_changes();
    let seed = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt")
        .unwrap();
    let scratch = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "scratch.txt")
        .unwrap();
    assert_eq!(app.source_control.keys, KeyStop::Message);
    assert!(app.editor.diff.is_none());

    // Tab enters the list on its first drawn row: the CHANGES row.
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::List);
    assert_eq!(app.source_control.selected_change, Some(seed));

    // Left folds the selected row's section; the pick stays on the hidden row
    // (so Right can unfold it) but its keys act on nothing.
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert!(app.source_control.section_collapsed(ChangeSection::Changes));
    assert_eq!(app.source_control.selected_change, Some(seed));
    assert!(!app.source_control.entry_visible(seed));
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        app.editor.diff.is_none(),
        "Enter on a folded row opens no diff"
    );
    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    assert!(
        app.source_control
            .entries
            .iter()
            .all(|e| e.kind.section() != ChangeSection::Staged),
        "s on a folded row stages nothing: {:?}",
        app.source_control.entries
    );
    press(&mut app, KeyCode::Char('s'), KeyModifiers::SUPER);
    assert_eq!(app.status, "No change selected to stage");
    assert!(
        app.source_control
            .entries
            .iter()
            .all(|e| e.kind.section() != ChangeSection::Staged),
        "Cmd+S on a folded row stages nothing: {:?}",
        app.source_control.entries
    );

    // Down steps to the nearest visible row in that direction (UNTRACKED) ...
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.source_control.selected_change, Some(scratch));
    assert!(app.source_control.entry_visible(scratch));
    // ... and Up from the only visible row hands the keys to the message box.
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::Message);

    // Right unfolds the selected row's section, even from its hidden row.
    app.source_control.keys = KeyStop::List;
    app.source_control.selected_change = Some(seed);
    press(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert!(!app.source_control.section_collapsed(ChangeSection::Changes));
    assert!(app.source_control.entry_visible(seed));

    // Left with no selection does nothing; Right with no selection unfolds the
    // first folded section in drawn order.
    app.source_control.selected_change = None;
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert!(!app.source_control.section_collapsed(ChangeSection::Changes));
    app.source_control.collapse_section(ChangeSection::Changes);
    press(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert!(!app.source_control.section_collapsed(ChangeSection::Changes));

    // With every section folded, Up/Down stay in the list without panicking.
    app.source_control.collapse_section(ChangeSection::Changes);
    app.source_control
        .collapse_section(ChangeSection::Untracked);
    app.source_control.keys = KeyStop::List;
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.source_control.keys, KeyStop::List);
}

/// A COMMITS height dragged to a pin docks at the bottom; folding CHANGES
/// never changes the graph's height or position, and clearing the pin
/// returns the graph to its default height; a folded COMMITS docks its bar
/// on the side bar's last row(s), ignoring a pin until unfolded.
#[test]
fn source_control_folding_respects_a_pinned_commits_and_a_folded_graph() {
    use crate::git::ChangeSection;

    let (_tmp, mut app) = scm_ready_with_changes();
    let side = app.last_sidebar_area.expect("side bar drawn");
    let bottom = side.y + side.height;
    let free_graph_h = app.commit_graph.last_area.height;
    let free_graph_y = app.commit_graph.last_area.y;
    let soft = app.source_control.last_button_area.height == 1;
    let bar_h = if soft { 1 } else { 2 };
    let overlap = u16::from(soft);
    let x = app.source_control.last_list_area.x + 2;

    // A dragged pin docks the graph at its height; folding CHANGES pins the
    // header to the list bottom without resizing or moving the graph.
    app.commit_graph.pinned_height = Some(10);
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.height, 10);
    assert_eq!(app.commit_graph.last_area.y, bottom - 10);
    let changes_y =
        scm_section_header_row(&app, ChangeSection::Changes).expect("CHANGES header drawn");
    left_click(&mut app, x, changes_y);
    assert!(app.source_control.section_collapsed(ChangeSection::Changes));
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.height, 10);
    assert_eq!(app.commit_graph.last_area.y, bottom - 10);
    let list = app.source_control.last_list_area;
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Changes),
        Some(list.y + list.height - 1),
        "the folded CHANGES header pins to the list bottom"
    );

    // Clearing the pin gives the graph back its default height (the folded
    // rows stay with the list above, not with COMMITS).
    app.commit_graph.pinned_height = None;
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.height, free_graph_h);
    assert_eq!(app.commit_graph.last_area.y, free_graph_y);

    // A folded COMMITS is only its bar docked on the side bar's last row(s);
    // the strip above takes the full remaining height even with CHANGES
    // folded.
    app.commit_graph.collapsed = true;
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.height, bar_h);
    assert_eq!(app.commit_graph.last_area.y, bottom - bar_h);
    assert_eq!(
        app.source_control.last_area.height,
        side.height - bar_h + overlap
    );
    let list = app.source_control.last_list_area;
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Changes),
        Some(list.y + list.height - 1)
    );

    // Unfold COMMITS and the section: the starting layout returns exactly.
    app.commit_graph.collapsed = false;
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.height, free_graph_h);
    assert_eq!(app.commit_graph.last_area.y, free_graph_y);
    let changes_y =
        scm_section_header_row(&app, ChangeSection::Changes).expect("folded CHANGES header drawn");
    left_click(&mut app, x, changes_y);
    assert!(!app.source_control.section_collapsed(ChangeSection::Changes));
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.height, free_graph_h);
    assert_eq!(app.commit_graph.last_area.y, free_graph_y);
}

/// With COMMITS folded, folding CHANGES never resizes or moves its docked
/// bar: the strip keeps the full height above it, the folded CHANGES header
/// pins to the list bottom (directly above COMMITS on layered surfaces), and
/// a dragged pin is ignored while COMMITS is folded.
#[test]
fn source_control_folded_commits_docks_at_bottom_and_ignores_changes_folds() {
    use crate::git::ChangeSection;

    let (_tmp, mut app) = scm_ready_with_changes();
    let side = app.last_sidebar_area.expect("side bar drawn");
    let bottom = side.y + side.height;
    let soft = app.source_control.last_button_area.height == 1;
    let bar_h = if soft { 1 } else { 2 };
    let overlap = u16::from(soft);

    app.commit_graph.collapsed = true;
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.height, bar_h);
    assert_eq!(app.commit_graph.last_area.y, bottom - bar_h);
    assert_eq!(
        app.source_control.last_area.height,
        side.height - bar_h + overlap,
        "the strip fills the full height above the docked COMMITS bar"
    );
    let list = app.source_control.last_list_area;
    let mut changes_y =
        scm_section_header_row(&app, ChangeSection::Changes).expect("CHANGES header drawn");
    assert_eq!(changes_y, list.y, "the open list starts at the list top");
    let bar_y = app.commit_graph.last_area.y;

    // Folding CHANGES pins its header to the list bottom without moving the
    // docked COMMITS bar.
    let x = app.source_control.last_list_area.x + 2;
    left_click(&mut app, x, changes_y);
    assert!(app.source_control.section_collapsed(ChangeSection::Changes));
    draw(&mut app, 120, 40);
    assert_eq!(
        app.source_control.last_area.height,
        side.height - bar_h + overlap
    );
    assert_eq!(app.commit_graph.last_area.height, bar_h);
    assert_eq!(app.commit_graph.last_area.y, bar_y);
    let list = app.source_control.last_list_area;
    changes_y =
        scm_section_header_row(&app, ChangeSection::Changes).expect("folded CHANGES header drawn");
    assert_eq!(
        changes_y,
        list.y + list.height - 1,
        "the folded CHANGES header pins to the list bottom"
    );
    if soft {
        assert_eq!(
            app.commit_graph.last_area.y,
            changes_y + 1,
            "the pinned CHANGES header sits directly above the folded COMMITS bar"
        );
    }

    // A dragged pin is ignored while COMMITS stays folded.
    app.commit_graph.pinned_height = Some(10);
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.height, bar_h);
    assert_eq!(app.commit_graph.last_area.y, bar_y);

    // Unfolding CHANGES returns its header to the top and keeps the bar
    // docked; unfolding COMMITS hands the pin back.
    left_click(&mut app, x, changes_y);
    assert!(!app.source_control.section_collapsed(ChangeSection::Changes));
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.height, bar_h);
    assert_eq!(app.commit_graph.last_area.y, bar_y);
    let list = app.source_control.last_list_area;
    changes_y = scm_section_header_row(&app, ChangeSection::Changes).expect("CHANGES header drawn");
    assert_eq!(changes_y, list.y);

    app.commit_graph.collapsed = false;
    draw(&mut app, 120, 40);
    assert_eq!(app.commit_graph.last_area.height, 10);
    assert_eq!(
        app.commit_graph.last_area.y,
        side.y + side.height - 10,
        "the pinned graph docks at the bottom again"
    );
}

/// A change list longer than its strip keeps its area when a section folds:
/// the folded header pins to the bottom of the list (right above COMMITS),
/// the rows above stay with the open list, and folding the composer moves
/// the list top up without ever resizing COMMITS. Unfolding both restores
/// the scrolled allocation.
#[test]
fn source_control_folding_a_long_list_pins_folded_headers_to_bottom() {
    use crate::git::ChangeSection;

    let tmp = make_committed_repo();
    for i in 0..30 {
        std::fs::write(tmp.path().join(format!("scratch{i:02}.txt")), b"new\n").unwrap();
    }
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    assert!(wait_for_changes(&mut app, |a| a
        .source_control
        .entries
        .len()
        >= 30));
    app.set_sidebar_view(SidebarView::SourceControl);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !app.commit_graph.is_loaded() {
        app.sync_explorer_panels();
        assert!(std::time::Instant::now() < deadline, "COMMITS loads");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    draw(&mut app, 120, 40);
    let scm_h = app.source_control.last_area.height;
    let graph_y = app.commit_graph.last_area.y;
    let graph_h = app.commit_graph.last_area.height;
    let list = app.source_control.last_list_area;
    let list_top = list.y;

    let x = app.source_control.last_list_area.x + 2;
    let untracked_y =
        scm_section_header_row(&app, ChangeSection::Untracked).expect("UNTRACKED header drawn");
    assert_eq!(
        untracked_y, list_top,
        "UNTRACKED is the only section header"
    );
    left_click(&mut app, x, untracked_y);
    assert!(
        app.source_control
            .section_collapsed(ChangeSection::Untracked)
    );
    draw(&mut app, 120, 40);
    assert_eq!(app.source_control.last_area.height, scm_h);
    assert_eq!(app.commit_graph.last_area.y, graph_y);
    assert_eq!(app.commit_graph.last_area.height, graph_h);
    let list = app.source_control.last_list_area;
    let untracked_y = scm_section_header_row(&app, ChangeSection::Untracked)
        .expect("folded UNTRACKED header drawn");
    assert_eq!(
        untracked_y,
        list.y + list.height - 1,
        "the folded header pins to the bottom of the list"
    );
    assert_eq!(
        app.source_control.scroll, 0,
        "a folded list has nothing to scroll"
    );

    // Folding the composer as well moves the list top up but keeps COMMITS.
    let header = app.source_control.commit_header_area;
    left_click(&mut app, header.x + 2, header.y);
    assert!(app.source_control.commit_collapsed);
    draw(&mut app, 120, 40);
    assert_eq!(app.source_control.last_area.height, scm_h);
    assert_eq!(app.commit_graph.last_area.y, graph_y);
    assert_eq!(app.commit_graph.last_area.height, graph_h);
    assert_eq!(app.source_control.last_list_area.y, header.y + 1);
    let list = app.source_control.last_list_area;
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Untracked),
        Some(list.y + list.height - 1)
    );

    // Unfolding both returns the baseline allocation.
    let header = app.source_control.commit_header_area;
    left_click(&mut app, header.x + 2, header.y);
    draw(&mut app, 120, 40);
    let untracked_y = scm_section_header_row(&app, ChangeSection::Untracked)
        .expect("folded UNTRACKED header drawn");
    left_click(&mut app, x, untracked_y);
    draw(&mut app, 120, 40);
    assert_eq!(app.source_control.last_area.height, scm_h);
    assert_eq!(app.commit_graph.last_area.y, graph_y);
    assert_eq!(app.commit_graph.last_area.height, graph_h);
    assert_eq!(
        scm_section_header_row(&app, ChangeSection::Untracked),
        Some(list_top)
    );
}

/// 打开 COMMITS 分支过滤 / 设置弹层用的测试 App：真实仓库、Source Control
/// 显示、COMMITS 持有键盘，分支缓存与标题状态同步就绪，且不依赖后台刷新
/// 线程的时序。
fn commit_filter_app() -> (tempfile::TempDir, App) {
    let tmp = commit_actions_repo();
    let mut app = commit_graph_app(tmp.path());
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.commit_graph_branches = crate::git::commit_graph_branches(tmp.path());
    app.sync_commit_graph_header();
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    draw(&mut app, 110, 44);
    (tmp, app)
}

/// 断言一次视图操作触发了 COMMITS 图刷新（job 启动或排队），然后清掉状态
/// 让下一步可以独立断言。
fn assert_graph_refreshed_and_clear(app: &mut App, what: &str) {
    assert!(
        app.graph_fetch.is_some() || app.graph_refetch_queued,
        "{what} 应触发 COMMITS 图刷新"
    );
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
}

#[test]
fn commit_filter_popup_opens_from_commits_keys_and_routes_input() {
    let (_tmp, mut app) = commit_filter_app();

    // F 打开过滤弹层，分支列表来自真实仓库；设置弹层保持关闭。
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    let (first_branch, last_index) = {
        let popup = app.commit_filter.as_ref().expect("F 应打开 Filter Branches");
        assert!(popup.branches.iter().any(|b| b.name == "main"));
        assert!(popup.branches.iter().any(|b| b.name == "feature"));
        assert!(app.commit_settings.is_none());
        assert_eq!(popup.selected, 1, "默认高亮第一个分支");
        (popup.branches[0].name.clone(), popup.branches.len())
    };
    assert_eq!(last_index, 2);
    assert_eq!(app.commit_graph_branches.len(), 2);

    // 弹层打开后按键进过滤输入框，不穿透到 COMMITS 的快捷键。
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert_eq!(app.commit_filter.as_ref().unwrap().query, "f");
    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    assert_eq!(app.commit_filter.as_ref().unwrap().query, "fs");
    assert_eq!(
        app.commit_filter.as_ref().unwrap().selected,
        0,
        "无匹配时高亮首行"
    );
    press(&mut app, KeyCode::Backspace, KeyModifiers::NONE);
    assert_eq!(app.commit_filter.as_ref().unwrap().query, "f");
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::Home, KeyModifiers::NONE);
    press(&mut app, KeyCode::Delete, KeyModifiers::NONE);
    assert_eq!(app.commit_filter.as_ref().unwrap().query, "");
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::End, KeyModifiers::NONE);
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    press(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(app.commit_filter.as_ref().unwrap().query, "");

    // ↑↓ 与 Ctrl+K/J 在首行和分支行之间循环（loopback）。
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 0);
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(
        app.commit_filter.as_ref().unwrap().selected,
        last_index,
        "首行向上回绕到最后一个分支"
    );
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 0);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::CONTROL);
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::Char('k'), KeyModifiers::CONTROL);
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 0);
    press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
    assert_eq!(
        app.commit_filter.as_ref().unwrap().selected,
        10 % (last_index + 1)
    );
    press(&mut app, KeyCode::PageUp, KeyModifiers::NONE);
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 0);

    // Enter / Esc 都关闭弹层。
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.commit_filter.is_none());
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(app.commit_filter.is_some());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_filter.is_none());

    // S 打开设置弹层；打开时普通键被截获，不穿透到 COMMITS/过滤入口。
    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    assert!(app.commit_settings.is_some());
    assert!(app.commit_filter.is_none());
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(app.commit_filter.is_none(), "设置弹层打开时 F 不应穿透");
    assert!(app.commit_settings.is_some());
    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    assert!(app.commit_settings.is_some(), "S 不关闭设置弹层");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_settings.is_none());

    // 过滤弹层打开时再打开设置入口不可达（无快捷键）；反之打开设置时
    // 直接调用 open_commit_filter_popup 会先关掉设置弹层。
    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    app.open_commit_filter_popup();
    assert!(app.commit_filter.is_some());
    assert!(app.commit_settings.is_none());
    app.open_commit_settings_popup();
    assert!(app.commit_settings.is_some());
    assert!(app.commit_filter.is_none());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_settings.is_none());

    // 新打开的弹层默认是 Show All 模式；Space 在首个分支上退出 Show All，
    // 只选中该分支，标题摘要也只显示它。
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(app
        .commit_filter
        .as_ref()
        .unwrap()
        .show_all_checked(&app.commit_graph_options));
    app.commit_filter.as_mut().unwrap().selected = 1;
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(!app
        .commit_filter
        .as_ref()
        .unwrap()
        .show_all_checked(&app.commit_graph_options));
    assert!(!app.commit_graph_options.unselected.contains(&first_branch));
    assert_eq!(app.commit_graph_options.unselected.len(), 1);
    assert!(app.commit_graph.filter_active());
    assert_eq!(app.commit_graph.filter_names(), &[first_branch]);
    assert_graph_refreshed_and_clear(&mut app, "Show All 下选择首个分支");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
}

#[test]
fn commit_filter_toggle_rows_update_selection_header_and_refresh() {
    let (_tmp, mut app) = commit_filter_app();
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    let branches: Vec<String> = app
        .commit_filter
        .as_ref()
        .unwrap()
        .branches
        .iter()
        .map(|b| b.name.clone())
        .collect();
    let (first, second) = (branches[0].clone(), branches[1].clone());

    // 初始 Show All：只勾 Show All，无摘要（标题只显示图标）。
    assert!(app
        .commit_filter
        .as_ref()
        .unwrap()
        .show_all_checked(&app.commit_graph_options));
    assert!(!app.commit_graph.filter_active());
    assert!(app.commit_graph.filter_names().is_empty());

    // Show All 模式下在第一个分支按 Space：退出 Show All，只选中该分支；
    // unselected 是其余所有分支，标题摘要只显示第一个分支。
    app.commit_filter.as_mut().unwrap().selected = 1;
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(!app
        .commit_filter
        .as_ref()
        .unwrap()
        .show_all_checked(&app.commit_graph_options));
    assert!(!app.commit_graph_options.unselected.contains(&first));
    assert_eq!(app.commit_graph_options.unselected.len(), 1);
    assert!(app.commit_graph_options.unselected.contains(&second));
    assert!(app.commit_graph.filter_active());
    assert_eq!(app.commit_graph.filter_names(), &[first.clone()]);
    assert_graph_refreshed_and_clear(&mut app, "Show All 下选择首个分支");

    // 显式模式下在首行按 Space：回到 Show All（清空 unselected）。
    app.commit_filter.as_mut().unwrap().selected = 0;
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(app.commit_graph_options.unselected.is_empty());
    assert!(app
        .commit_filter
        .as_ref()
        .unwrap()
        .show_all_checked(&app.commit_graph_options));
    assert!(!app.commit_graph.filter_active());
    assert!(app.commit_graph.filter_names().is_empty());
    assert_graph_refreshed_and_clear(&mut app, "首行恢复 Show All");

    // Show All 已勾选时再按 Space：无变化、不触发刷新。
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(app.commit_graph_options.unselected.is_empty());
    assert!(app.graph_fetch.is_none() && !app.graph_refetch_queued);

    // Show All 下选择第一个分支 -> 只选它；再在同一个分支按 Space 取消它
    // 进入全不选：filter_active 为真但标题摘要名字为空。
    app.commit_filter.as_mut().unwrap().selected = 1;
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert_eq!(app.commit_graph.filter_names(), &[first.clone()]);
    assert_graph_refreshed_and_clear(&mut app, "Show All 下只选首个分支");
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(app.commit_graph_options.unselected.contains(&first));
    assert!(app.commit_graph_options.unselected.contains(&second));
    assert!(app.commit_graph.filter_active());
    assert!(app.commit_graph.filter_names().is_empty());
    assert_graph_refreshed_and_clear(&mut app, "取消最后一个分支");

    // 鼠标点击第二个分支行（当前全不选，显式模式）：只重新选中它。
    let list_rect = {
        draw(&mut app, 110, 44);
        app.commit_filter.as_ref().unwrap().last_list
    };
    left_click(&mut app, list_rect.x + 3, list_rect.y + 1);
    assert_eq!(app.commit_graph.filter_names(), &[second.clone()]);
    assert_graph_refreshed_and_clear(&mut app, "鼠标勾选第二个分支");

    // 显式模式下再选第一个分支：所有可见分支重新选满，回到 Show All 状态
    // （unselected 清空，标题摘要为空）。
    app.commit_filter.as_mut().unwrap().selected = 1;
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(app.commit_graph_options.unselected.is_empty());
    assert!(app
        .commit_filter
        .as_ref()
        .unwrap()
        .show_all_checked(&app.commit_graph_options));
    assert!(!app.commit_graph.filter_active());
    assert!(app.commit_graph.filter_names().is_empty());
    assert_graph_refreshed_and_clear(&mut app, "显式勾选剩余分支后回到 Show All");

    // 搜索只匹配第二个分支：Show All 仍勾选；在其上按 Space 退出 Show All
    // 并只选中该匹配分支，再按 Space 取消它进入全不选。
    {
        let popup = app.commit_filter.as_mut().unwrap();
        popup.query = second.clone();
        let opts = app.commit_graph_options.clone();
        popup.reset_after_query_change(&opts);
        assert!(popup.show_all_checked(&opts));
        assert_eq!(popup.selected, 1);
    }
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(!app.commit_graph_options.unselected.contains(&second));
    assert!(app.commit_graph_options.unselected.contains(&first));
    assert_eq!(app.commit_graph.filter_names(), &[second.clone()]);
    assert_graph_refreshed_and_clear(&mut app, "搜索匹配下只选第二个分支");
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(app.commit_graph_options.unselected.contains(&first));
    assert!(app.commit_graph_options.unselected.contains(&second));
    assert!(app.commit_graph.filter_active());
    assert!(app.commit_graph.filter_names().is_empty());
    assert_graph_refreshed_and_clear(&mut app, "搜索匹配下取消第二个分支");

    // 搜索无匹配时首行 Show All 仍可点击：恢复逻辑全选并刷新。
    {
        let popup = app.commit_filter.as_mut().unwrap();
        popup.query = "no-such-branch".to_string();
        let opts = app.commit_graph_options.clone();
        popup.reset_after_query_change(&opts);
        assert_eq!(popup.selected, 0);
    }
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(app.commit_graph_options.unselected.is_empty());
    assert!(app
        .commit_filter
        .as_ref()
        .unwrap()
        .show_all_checked(&app.commit_graph_options));
    assert_graph_refreshed_and_clear(&mut app, "无匹配时 Show All 恢复全选");

    // 无效分支行（selected 超出匹配范围）不改状态、不刷新。
    {
        let popup = app.commit_filter.as_mut().unwrap();
        popup.query.clear();
        popup.selected = 99;
    }
    let before_unselected = app.commit_graph_options.unselected.clone();
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert_eq!(app.commit_graph_options.unselected, before_unselected);
    assert!(app.graph_fetch.is_none() && !app.graph_refetch_queued);

    // Ctrl+R 切换 Show Remote Branches：翻转开关、clamp 高亮并刷新图。
    app.commit_filter
        .as_mut()
        .unwrap()
        .branches
        .push(crate::git::GraphBranch {
            name: "origin/remote-only".to_string(),
            full_ref: "refs/remotes/origin/remote-only".to_string(),
            commit_hash: String::new(),
            is_remote: true,
            age_secs: 1,
        });
    app.commit_graph_options.unselected.clear();
    {
        let popup = app.commit_filter.as_mut().unwrap();
        popup.query.clear();
        popup.selected = 3;
    }
    assert_eq!(
        app.commit_filter
            .as_ref()
            .unwrap()
            .matched_branches(&app.commit_graph_options)
            .len(),
        3
    );
    press(&mut app, KeyCode::Char('r'), KeyModifiers::CONTROL);
    assert!(!app.commit_graph_options.show_remote_branches);
    assert_eq!(
        app.commit_filter.as_ref().unwrap().selected,
        2,
        "关闭远端后高亮压回本地分支范围"
    );
    assert_graph_refreshed_and_clear(&mut app, "Ctrl+R 关闭远端");
    press(&mut app, KeyCode::Char('r'), KeyModifiers::CONTROL);
    assert!(app.commit_graph_options.show_remote_branches);
    assert_graph_refreshed_and_clear(&mut app, "Ctrl+R 打开远端");

    // 关闭弹层保留勾选状态。
    let kept = app.commit_graph_options.unselected.clone();
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_filter.is_none());
    assert_eq!(app.commit_graph_options.unselected, kept);
}

#[test]
fn commit_filter_popup_is_centered_top_aligned_and_taller() {
    let (_tmp, mut app) = commit_filter_app();
    let branches: Vec<crate::git::GraphBranch> = (0..20)
        .map(|i| crate::git::GraphBranch {
            name: format!("branch-{i:02}"),
            full_ref: format!("refs/heads/branch-{i:02}"),
            commit_hash: String::new(),
            is_remote: false,
            age_secs: 60 + i as i64 * 60,
        })
        .collect();
    app.commit_filter = Some(crate::widgets::commit_filter::CommitFilterPopup::new(branches));

    // 20 个分支全部显示为 20 行列表（旧上限 10），总高 30；水平居中、顶部对齐。
    draw(&mut app, 110, 44);
    let popup = app.commit_filter.as_ref().unwrap();
    assert_eq!(popup.last_rect.y, 0, "弹层垂直 top 对齐");
    assert_eq!(popup.last_rect.width, 58);
    assert_eq!(popup.last_rect.x, (110 - 58) / 2, "弹层水平居中");
    assert_eq!(popup.last_rect.height, 30, "20 个分支总高 30（列表 20 行）");
    assert_eq!(popup.last_list.height, 20, "列表显示 20 行，高于旧上限 10");

    // 30 行屏幕：高度受屏幕约束并留出底部 2 行边距 → 列表 18 行、总高 28，
    // 仍居中、top 对齐。
    draw(&mut app, 110, 30);
    let popup = app.commit_filter.as_ref().unwrap();
    assert_eq!(popup.last_rect.y, 0);
    assert_eq!(popup.last_rect.x, (110 - 58) / 2);
    assert_eq!(popup.last_rect.height, 28, "30 行屏幕留 2 行底部边距：10 + 18");
    assert_eq!(popup.last_list.height, 18);

    // 窄屏（40 列）：宽度夹到屏幕宽度并水平居中，仍 top 对齐。
    draw(&mut app, 40, 30);
    let popup = app.commit_filter.as_ref().unwrap();
    assert_eq!(popup.last_rect.width, 40);
    assert_eq!(popup.last_rect.x, 0);
    assert_eq!(popup.last_rect.y, 0);
    assert_eq!(popup.last_rect.height, 28);

    // 只匹配少量分支时按内容收窄：1 个匹配 → 列表最小 3 行、总高 13，
    // 仍 top 对齐与居中。
    if let Some(popup) = app.commit_filter.as_mut() {
        popup.query = "branch-03".to_string();
        let opts = app.commit_graph_options.clone();
        popup.reset_after_query_change(&opts);
    }
    draw(&mut app, 110, 44);
    let popup = app.commit_filter.as_ref().unwrap();
    assert_eq!(popup.last_rect.height, 13);
    assert_eq!(popup.last_rect.y, 0);
    assert_eq!(popup.last_rect.x, (110 - 58) / 2);
    assert_eq!(popup.last_list.height, 3);
}

#[test]
fn commit_settings_popup_toggles_each_setting_and_refreshes() {
    let (_tmp, mut app) = commit_filter_app();
    assert_eq!(
        app.commit_graph_options,
        crate::git::CommitGraphOptions::default()
    );

    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    assert!(app.commit_settings.is_some());
    assert_eq!(app.commit_settings.as_ref().unwrap().selected, 0);

    // Show Stashes（默认开）：Space 关闭并刷新。
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(!app.commit_graph_options.show_stashes);
    assert_graph_refreshed_and_clear(&mut app, "切换 Show Stashes");

    // Ctrl+J 到 Show Tags；Enter 切换并刷新。
    press(&mut app, KeyCode::Char('j'), KeyModifiers::CONTROL);
    assert_eq!(app.commit_settings.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(!app.commit_graph_options.show_tags);
    assert_graph_refreshed_and_clear(&mut app, "切换 Show Tags");

    // Down 到 reflogs；Space 打开并刷新。
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.commit_settings.as_ref().unwrap().selected, 2);
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(app.commit_graph_options.show_reflogs);
    assert_graph_refreshed_and_clear(&mut app, "切换 reflogs");

    // Ctrl+J 到 first_parent；Space 打开并刷新。
    press(&mut app, KeyCode::Char('j'), KeyModifiers::CONTROL);
    assert_eq!(app.commit_settings.as_ref().unwrap().selected, 3);
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(app.commit_graph_options.first_parent);
    assert_graph_refreshed_and_clear(&mut app, "切换 first-parent");

    // Ctrl+J 回绕到第一项；Ctrl+K 回绕到最后一项；Up/Down 相邻移动。
    press(&mut app, KeyCode::Char('j'), KeyModifiers::CONTROL);
    assert_eq!(app.commit_settings.as_ref().unwrap().selected, 0);
    press(&mut app, KeyCode::Char('k'), KeyModifiers::CONTROL);
    assert_eq!(app.commit_settings.as_ref().unwrap().selected, 3);
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.commit_settings.as_ref().unwrap().selected, 2);
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.commit_settings.as_ref().unwrap().selected, 3);

    // Esc 关闭后再按 S 打开：本会话内的四个选项值保留。
    let saved = app.commit_graph_options.clone();
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_settings.is_none());
    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    assert!(app.commit_settings.is_some());
    assert_eq!(app.commit_graph_options, saved);
    assert!(!app.commit_graph_options.show_stashes);
    assert!(!app.commit_graph_options.show_tags);
    assert!(app.commit_graph_options.show_reflogs);
    assert!(app.commit_graph_options.first_parent);
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
}

#[test]
fn commit_popups_handle_mouse_clicks_scroll_and_outside_close() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let (_tmp, mut app) = commit_filter_app();

    // --- Filter Branches 弹层 ---
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    draw(&mut app, 110, 44);
    let branches: Vec<String> = app
        .commit_filter
        .as_ref()
        .unwrap()
        .branches
        .iter()
        .map(|b| b.name.clone())
        .collect();
    assert_eq!(branches.len(), 2);
    let (first, second) = (branches[0].clone(), branches[1].clone());
    let (rect, list, summary) = {
        let p = app.commit_filter.as_ref().unwrap();
        (p.last_rect, p.last_list, p.last_summary)
    };
    assert!(rect.width > 0 && list.height > 0);
    assert_eq!(rect.y, 0, "过滤弹层垂直 top 对齐");
    assert_eq!(rect.x, (110 - rect.width) / 2, "过滤弹层水平居中");
    assert_eq!(rect.width, 58);
    assert_eq!(rect.height, 13, "2 个分支配最小 3 行列表、总高 13");

    // 点击弹层内部（摘要行）不关闭。
    left_click(&mut app, summary.x + 2, summary.y);
    assert!(app.commit_filter.is_some());

    // 滚轮在首行与分支行之间移动高亮。
    let initial_selected = app.commit_filter.as_ref().unwrap().selected;
    app.handle_mouse(mouse(MouseEventKind::ScrollDown, list.x + 1, list.y));
    assert_eq!(
        app.commit_filter.as_ref().unwrap().selected,
        initial_selected + 1
    );
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, list.x + 1, list.y));
    assert_eq!(
        app.commit_filter.as_ref().unwrap().selected,
        initial_selected
    );

    // Show All 模式下点击第二行分支：只选中第二个分支，Show All 解除。
    left_click(&mut app, list.x + 3, list.y + 1);
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 2);
    assert!(!app.commit_graph_options.unselected.contains(&second));
    assert_eq!(app.commit_graph_options.unselected.len(), 1);
    assert!(app.commit_graph_options.unselected.contains(&first));
    assert!(!app
        .commit_filter
        .as_ref()
        .unwrap()
        .show_all_checked(&app.commit_graph_options));
    assert!(app.commit_graph.filter_active());
    assert_eq!(app.commit_graph.filter_names(), &[second.clone()]);
    assert_graph_refreshed_and_clear(&mut app, "鼠标在 Show All 下选择分支");

    // 显式模式下点击第一行分支：选中它，所有分支都选中 -> 回到 Show All。
    left_click(&mut app, list.x + 3, list.y);
    assert!(app.commit_graph_options.unselected.is_empty());
    assert!(app
        .commit_filter
        .as_ref()
        .unwrap()
        .show_all_checked(&app.commit_graph_options));
    assert!(!app.commit_graph.filter_active());
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 1);
    assert_graph_refreshed_and_clear(&mut app, "鼠标显式多选填满回到 Show All");

    // 已处于 Show All 时再点击首行 Show All：无变化、不触发刷新。
    draw(&mut app, 110, 44);
    let toggle_row = app.commit_filter.as_ref().unwrap().last_show_all;
    left_click(&mut app, toggle_row.x + 2, toggle_row.y);
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 0);
    assert!(app.commit_graph_options.unselected.is_empty());
    assert!(app.graph_fetch.is_none() && !app.graph_refetch_queued);

    // 点击第二行分支退出 Show All（只选第二个分支），再点击首行 Show All 恢复全选。
    draw(&mut app, 110, 44);
    let list = app.commit_filter.as_ref().unwrap().last_list;
    left_click(&mut app, list.x + 3, list.y + 1);
    assert_eq!(app.commit_graph_options.unselected.len(), 1);
    assert_eq!(app.commit_graph.filter_names(), &[second.clone()]);
    assert_graph_refreshed_and_clear(&mut app, "鼠标再次只选第二个分支");
    draw(&mut app, 110, 44);
    let toggle_row = app.commit_filter.as_ref().unwrap().last_show_all;
    left_click(&mut app, toggle_row.x + 2, toggle_row.y);
    assert!(app.commit_graph_options.unselected.is_empty());
    assert!(app
        .commit_filter
        .as_ref()
        .unwrap()
        .show_all_checked(&app.commit_graph_options));
    assert!(!app.commit_graph.filter_active());
    assert_graph_refreshed_and_clear(&mut app, "鼠标点击 Show All 恢复全选");

    // 点击 Show Remote Branches 开关：翻转并刷新；再点恢复。
    draw(&mut app, 110, 44);
    let remote_row = app.commit_filter.as_ref().unwrap().last_remote;
    let before_remote = app.commit_graph_options.show_remote_branches;
    left_click(&mut app, remote_row.x + 2, remote_row.y);
    assert_ne!(app.commit_graph_options.show_remote_branches, before_remote);
    assert_graph_refreshed_and_clear(&mut app, "鼠标点击远端开关 1");
    left_click(&mut app, remote_row.x + 2, remote_row.y);
    assert_eq!(app.commit_graph_options.show_remote_branches, before_remote);
    assert_graph_refreshed_and_clear(&mut app, "鼠标点击远端开关 2");

    // 点击弹层外部（左键）关闭。
    draw(&mut app, 110, 44);
    let rect = app.commit_filter.as_ref().unwrap().last_rect;
    let outside_x = rect.x + rect.width + 2;
    assert!(outside_x < 110, "外部点击点应在屏幕内：{outside_x}");
    left_click(&mut app, outside_x, rect.y + 2);
    assert!(app.commit_filter.is_none(), "点击外部应关闭过滤弹层");

    // --- COMMITS Settings 弹层 ---
    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    assert!(app.commit_settings.is_some());
    draw(&mut app, 110, 44);
    let (s_rect, s_list) = {
        let p = app.commit_settings.as_ref().unwrap();
        (p.last_rect, p.last_list)
    };
    assert!(s_rect.width > 0 && s_list.height == 4);

    // 点击第二行（Show Tags）：选中并切换，触发刷新。
    left_click(&mut app, s_list.x + 2, s_list.y + 1);
    assert_eq!(app.commit_settings.as_ref().unwrap().selected, 1);
    assert!(!app.commit_graph_options.show_tags);
    assert_graph_refreshed_and_clear(&mut app, "鼠标切换 Show Tags");

    // 点击弹层内非选项行（说明区域）：不关闭、不切换。
    draw(&mut app, 110, 44);
    let s_list = app.commit_settings.as_ref().unwrap().last_list;
    let before_opts = app.commit_graph_options.clone();
    left_click(&mut app, s_list.x + 2, s_list.y + 6);
    assert!(app.commit_settings.is_some(), "弹层内非选项区域不关闭");
    assert_eq!(app.commit_graph_options, before_opts);

    // 滚轮在设置项之间循环移动高亮。
    app.handle_mouse(mouse(MouseEventKind::ScrollDown, s_list.x + 2, s_list.y));
    assert_eq!(app.commit_settings.as_ref().unwrap().selected, 2);
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, s_list.x + 2, s_list.y));
    assert_eq!(app.commit_settings.as_ref().unwrap().selected, 1);

    // 右键点击弹层外部也关闭。
    let outside_x = s_rect.x + s_rect.width + 2;
    assert!(outside_x < 110, "外部点击点应在屏幕内：{outside_x}");
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Right),
        outside_x,
        s_rect.y + 2,
    ));
    assert!(app.commit_settings.is_none(), "右键点击外部应关闭设置弹层");
}

#[test]
fn commit_graph_header_buttons_open_popups_before_folding_header() {
    let (_tmp, mut app) = commit_filter_app();

    // 展开状态点击过滤图标：打开弹层、不折叠、不进入拖拽。
    draw(&mut app, 110, 44);
    let filter_area = app.commit_graph.filter_area;
    assert!(filter_area.width > 1, "过滤热区应覆盖图标到齿轮前整段空白");
    left_click(&mut app, filter_area.x, filter_area.y);
    assert!(app.commit_filter.is_some());
    assert!(app.commit_settings.is_none());
    assert!(!app.commit_graph.collapsed, "点击过滤入口不应折叠 COMMITS");
    assert!(app.gesture.is_none(), "点击过滤入口不应开始拖拽");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 未过滤时标题显示 `$ All Branches`：点击热区中间的空白区域也打开过滤
    // 弹层，而不是触发 COMMITS 折叠。
    draw(&mut app, 110, 44);
    let filter_area = app.commit_graph.filter_area;
    let blank_x = filter_area.x + filter_area.width / 2;
    assert!(
        blank_x > filter_area.x && blank_x < app.commit_graph.settings_area.x,
        "热区中间点击点应在过滤热区内且在齿轮左侧"
    );
    left_click(&mut app, blank_x, filter_area.y);
    assert!(app.commit_filter.is_some(), "点击过滤热区中间空白应打开过滤弹层");
    assert!(app.commit_settings.is_none());
    assert!(!app.commit_graph.collapsed, "点击过滤热区中间空白不应折叠 COMMITS");
    assert!(app.gesture.is_none(), "点击过滤热区中间空白不应开始拖拽");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 展开状态点击齿轮：打开设置弹层、不折叠。
    draw(&mut app, 110, 44);
    let settings_area = app.commit_graph.settings_area;
    left_click(&mut app, settings_area.x, settings_area.y);
    assert!(app.commit_settings.is_some());
    assert!(app.commit_filter.is_none());
    assert!(!app.commit_graph.collapsed, "点击齿轮不应折叠 COMMITS");
    assert!(app.gesture.is_none(), "点击齿轮不应开始拖拽");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 折叠状态点击过滤热区空白：打开弹层并展开 COMMITS 显示提交图。
    app.commit_graph.collapsed = true;
    draw(&mut app, 110, 44);
    let filter_area = app.commit_graph.filter_area;
    let blank_x = filter_area.x + filter_area.width / 2;
    left_click(&mut app, blank_x, filter_area.y);
    assert!(app.commit_filter.is_some());
    assert!(
        !app.commit_graph.collapsed,
        "折叠状态下点击过滤热区应展开 COMMITS 显示提交"
    );
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 折叠状态点击齿轮：保持折叠（不展开）。
    app.commit_graph.collapsed = true;
    draw(&mut app, 110, 44);
    let settings_area = app.commit_graph.settings_area;
    left_click(&mut app, settings_area.x, settings_area.y);
    assert!(app.commit_settings.is_some());
    assert!(app.commit_filter.is_none());
    assert!(app.commit_graph.collapsed, "折叠状态下点击齿轮不应展开");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 折叠状态点击标题文字（非过滤/齿轮热区）才展开 COMMITS。
    draw(&mut app, 110, 44);
    let title_x = app.commit_graph.filter_area.x - 4;
    let header_y = app.commit_graph.filter_area.y;
    assert!(!app.commit_graph.click_filter_button(title_x, header_y));
    assert!(!app.commit_graph.click_settings_button(title_x, header_y));
    left_click(&mut app, title_x, header_y);
    assert!(!app.commit_graph.collapsed, "点击标题其它位置展开 COMMITS");
    assert!(app.commit_filter.is_none());
    assert!(app.commit_settings.is_none());

    // 展开状态点击同一标题文字仍可折叠 COMMITS。
    draw(&mut app, 110, 44);
    let title_x = app.commit_graph.filter_area.x - 4;
    let header_y = app.commit_graph.filter_area.y;
    left_click(&mut app, title_x, header_y);
    assert!(app.commit_graph.collapsed, "点击 ▾ COMMITS 标题折叠 COMMITS");
}

#[test]
fn commit_graph_header_tooltip_shows_entry_hints_and_full_branch_names() {
    let (_tmp, mut app) = commit_filter_app();
    draw(&mut app, 110, 44);
    let filter_area = app.commit_graph.filter_area;
    let settings_area = app.commit_graph.settings_area;

    // 未过滤：悬浮过滤图标提示入口与快捷键，悬浮齿轮提示设置入口。
    app.pointer_cell = Some((filter_area.x, filter_area.y));
    let screen = draw_screen(&mut app, 110, 44);
    assert!(screen.contains("Filter Branches (F)"), "got:\n{screen}");
    app.pointer_cell = Some((settings_area.x, settings_area.y));
    let screen = draw_screen(&mut app, 110, 44);
    assert!(screen.contains("COMMITS Settings (S)"), "got:\n{screen}");
    app.pointer_cell = None;

    // 过滤生效：标题行摘要截断；悬浮摘要后 tooltip 显示完整分支名。
    let full_names = vec![
        "yaoj/40g-otp".to_string(),
        "origin/remote-only".to_string(),
        "main".to_string(),
    ];
    app.commit_graph.set_filter_state(true, full_names);
    let screen = draw_screen(&mut app, 110, 44);
    let header_row = app.commit_graph.filter_area.y as usize;
    let header_line = screen.lines().nth(header_row).unwrap_or_default();
    assert!(
        header_line.contains('…'),
        "标题摘要应处于截断状态：{header_line:?}"
    );
    assert!(
        !header_line.contains("origin/remote-only"),
        "标题摘要应截断完整分支名：{header_line:?}"
    );
    let filter_area = app.commit_graph.filter_area;
    app.pointer_cell = Some((filter_area.x + 1, filter_area.y));
    let screen = draw_screen(&mut app, 110, 44);
    let full = "yaoj/40g-otp, origin/remote-only & main";
    assert!(
        screen.contains(full),
        "tooltip 应显示完整分支名 {full:?}：\n{screen}"
    );

    // 弹层打开时不渲染摘要 tooltip。
    app.commit_filter = Some(crate::widgets::commit_filter::CommitFilterPopup::new(
        app.commit_graph_branches.clone(),
    ));
    let screen = draw_screen(&mut app, 110, 44);
    assert!(
        !screen.contains(full),
        "弹层打开时不应渲染摘要 tooltip：\n{screen}"
    );
    app.commit_filter = None;

    // 过滤生效但一个分支都没选：tooltip 显示 (no branches selected)。
    app.commit_graph.set_filter_state(true, Vec::new());
    let _ = draw_screen(&mut app, 110, 44);
    let filter_area = app.commit_graph.filter_area;
    app.pointer_cell = Some((filter_area.x, filter_area.y));
    let screen = draw_screen(&mut app, 110, 44);
    assert!(
        screen.contains("(no branches selected)"),
        "got:\n{screen}"
    );

    // 指针移开后不显示 tooltip。
    app.pointer_cell = Some((80, 2));
    let screen = draw_screen(&mut app, 110, 44);
    assert!(
        !screen.contains("(no branches selected)"),
        "指针不在入口上不应显示 tooltip：\n{screen}"
    );
}

#[test]
fn graph_reply_installs_branches_and_syncs_commit_filter_header() {
    let (_tmp, mut app) = commit_filter_app();
    let branches = app.commit_graph_branches.clone();
    assert_eq!(branches.len(), 2);
    app.commit_graph_options
        .unselected
        .insert(branches[0].name.clone());
    app.commit_graph.set_filter_state(false, Vec::new());

    // 匹配当前 root / revspec 的 reply：安装分支并同步标题摘要。
    app.graph_fetch = Some(crate::jobs::Job::finished((
        app.active_scm_root.clone(),
        None,
        crate::git::layout_graph(Vec::new()),
        branches.clone(),
    )));
    app.sync_explorer_panels();
    assert_eq!(app.commit_graph_branches, branches);
    assert!(app.commit_graph.filter_active());
    assert_eq!(
        app.commit_graph.filter_names(),
        &[branches[1].name.clone()]
    );

    // revspec 不匹配的旧 reply 不应覆盖分支缓存与标题摘要，并清掉挂起的 j 导航。
    let stale = vec![crate::git::GraphBranch {
        name: "stale".to_string(),
        full_ref: "refs/heads/stale".to_string(),
        commit_hash: String::new(),
        is_remote: false,
        age_secs: 0,
    }];
    app.graph_revspec = Some("main..feature".to_string());
    app.graph_nav_pending = Some(("deadbeefdeadbeef".to_string(), true));
    app.graph_center_pending = Some(("deadbeefdeadbeef".to_string(), None));
    app.graph_fetch = Some(crate::jobs::Job::finished((
        app.active_scm_root.clone(),
        None,
        crate::git::layout_graph(Vec::new()),
        stale,
    )));
    app.sync_explorer_panels();
    assert_eq!(
        app.commit_graph_branches, branches,
        "stale revspec 不应覆盖分支列表"
    );
    assert_eq!(
        app.commit_graph.filter_names(),
        &[branches[1].name.clone()]
    );
    assert!(
        app.graph_nav_pending.is_none(),
        "未应用到当前视图的图回复应清掉挂起导航"
    );
    assert!(
        app.graph_center_pending.is_none(),
        "未应用到当前视图的图回复应清掉挂起居中恢复"
    );
    app.graph_revspec = None;
}

#[test]
fn commit_filter_state_resets_off_source_control_and_on_repo_switch() {
    let (_tmp, mut app) = commit_filter_app();
    let branches = app.commit_graph_branches.clone();
    assert_eq!(branches.len(), 2);

    // 改四个显示选项 + 取消分支 + 打开两个弹层。
    app.commit_graph_options
        .unselected
        .insert(branches[0].name.clone());
    app.commit_graph_options.show_remote_branches = false;
    app.commit_graph_options.show_stashes = false;
    app.commit_graph_options.show_tags = false;
    app.commit_graph_options.show_reflogs = true;
    app.commit_graph_options.first_parent = true;
    app.sync_commit_graph_header();
    app.commit_filter = Some(crate::widgets::commit_filter::CommitFilterPopup::new(
        branches.clone(),
    ));
    app.commit_settings = Some(crate::widgets::commit_settings::CommitSettingsPopup::new());
    draw(&mut app, 110, 44);
    assert!(app.commit_graph.filter_active());

    // reset_commit_graph_filter：清掉分支勾选 / 分支缓存 / 弹层，但保留四个
    // 显示选项。
    app.reset_commit_graph_filter();
    assert!(app.commit_graph_options.unselected.is_empty());
    assert!(app.commit_graph_branches.is_empty());
    assert!(app.commit_filter.is_none());
    assert!(app.commit_settings.is_none());
    assert!(!app.commit_graph.filter_active());
    assert!(app.commit_graph.filter_names().is_empty());
    assert!(!app.commit_graph_options.show_remote_branches);
    assert!(!app.commit_graph_options.show_stashes);
    assert!(!app.commit_graph_options.show_tags);
    assert!(app.commit_graph_options.show_reflogs);
    assert!(app.commit_graph_options.first_parent);

    // 离开 Source Control 绘制时（!scm_drawn）清理仍打开的弹层。
    app.commit_filter = Some(crate::widgets::commit_filter::CommitFilterPopup::new(
        Vec::new(),
    ));
    app.commit_settings = Some(crate::widgets::commit_settings::CommitSettingsPopup::new());
    app.set_sidebar_view(SidebarView::Explorer);
    app.show_tree = true;
    let screen = draw_screen(&mut app, 110, 44);
    assert!(app.commit_filter.is_none(), "离开 Source Control 后关闭过滤弹层");
    assert!(app.commit_settings.is_none(), "离开 Source Control 后关闭设置弹层");
    assert!(
        !screen.contains("Filter Branches"),
        "屏幕不应残留过滤弹层：\n{screen}"
    );
    assert!(
        !screen.contains("COMMITS Settings"),
        "屏幕不应残留设置弹层：\n{screen}"
    );

    // 不在 Source Control 或隐藏侧栏时，入口方法不打开弹层。
    app.open_commit_filter_popup();
    assert!(app.commit_filter.is_none());
    app.open_commit_settings_popup();
    assert!(app.commit_settings.is_none());
    app.set_sidebar_view(SidebarView::SourceControl);
    app.show_tree = false;
    app.open_commit_filter_popup();
    assert!(app.commit_filter.is_none());
    app.open_commit_settings_popup();
    assert!(app.commit_settings.is_none());
    app.show_tree = true;

    // 切换活动仓库（seed_active_scm）：清掉旧仓库的分支勾选、缓存与弹层，
    // 但保留四个显示选项。
    app.commit_graph_branches = branches.clone();
    app.commit_graph_options
        .unselected
        .insert(branches[0].name.clone());
    app.sync_commit_graph_header();
    app.commit_filter = Some(crate::widgets::commit_filter::CommitFilterPopup::new(
        branches.clone(),
    ));
    app.seed_active_scm(std::path::PathBuf::from("/some/other/repo"));
    assert!(app.commit_graph_options.unselected.is_empty(), "换仓库清空分支勾选");
    assert!(app.commit_graph_branches.is_empty(), "换仓库清空旧分支缓存");
    assert!(app.commit_filter.is_none());
    assert!(!app.commit_graph.filter_active());
    assert!(!app.commit_graph_options.show_remote_branches, "显示选项保留");
    assert!(!app.commit_graph_options.show_stashes);
    assert!(!app.commit_graph_options.show_tags);
    assert!(app.commit_graph_options.show_reflogs);
    assert!(app.commit_graph_options.first_parent);
}

/// 构造 j/k 导航测试用的提交图：m 是 a、b 的 merge；r 是 a、b 的共同父
/// （较新方向有两条子分支）；a 只有一个父/一个子 b 之外的兄弟关系。
fn commit_nav_graph_commit(hash: &str, parents: &[&str], summary: &str) -> crate::git::GraphCommit {
    crate::git::GraphCommit {
        hash: hash.to_string(),
        short_hash: hash.chars().take(7).collect(),
        parents: parents.iter().map(|p| p.to_string()).collect(),
        refs: Vec::new(),
        summary: summary.to_string(),
        author: "Tester".to_string(),
        timestamp: crate::git::current_unix_seconds() - 3600,
        age_secs: 3600,
    }
}

/// 给测试 App 装入固定图：行 0=m(merge a,b)，行 1=a(r)，行 2=b(r)，行 3=r。
fn install_commit_nav_graph(app: &mut App) {
    let commits = vec![
        commit_nav_graph_commit("m0000000", &["a0000000", "b0000000"], "merge"),
        commit_nav_graph_commit("a0000000", &["r0000000"], "main branch"),
        commit_nav_graph_commit("b0000000", &["r0000000"], "feature branch"),
        commit_nav_graph_commit("r0000000", &[], "root"),
    ];
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
}

#[test]
fn commit_graph_jk_navigates_branches_and_picks_merge_or_fork_choices() {
    let (_tmp, mut app) = commit_filter_app();
    install_commit_nav_graph(&mut app);
    app.commit_graph.select(0);
    draw(&mut app, 110, 44);

    // COMMITS 折叠时不响应 j/k。
    app.commit_graph.collapsed = true;
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_none(), "折叠时 j 不打开弹窗");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some("m0000000")
    );
    app.commit_graph.collapsed = false;

    // merge 节点按 j：较早方向弹出两父分支弹窗，按 lane 从左到右排列。
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    {
        let popup = app
            .commit_branch_popup
            .as_ref()
            .expect("merge 节点按 j 应打开分支选择弹窗");
        assert!(popup.older);
        assert_eq!(popup.title(), "选择要前往的分支（Merge 节点）");
        assert_eq!(
            popup
                .choices
                .iter()
                .map(|c| c.commit.hash.as_str())
                .collect::<Vec<_>>(),
            vec!["a0000000", "b0000000"]
        );
        assert_eq!(popup.choices[0].lane, 0);
        assert!(popup.choices[0].is_first_parent);
        assert_eq!(popup.choices[1].lane, 1);
        assert!(!popup.choices[1].is_first_parent);
        assert_eq!(popup.selected, 0);
    }

    // 弹窗内 j/k 与 ↑↓ 循环移动；Ctrl+J 不生效；其他按键不穿透到 COMMITS。
    press(&mut app, KeyCode::Char('j'), KeyModifiers::CONTROL);
    assert_eq!(app.commit_branch_popup.as_ref().unwrap().selected, 0);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert_eq!(app.commit_branch_popup.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::Char('k'), KeyModifiers::NONE);
    assert_eq!(app.commit_branch_popup.as_ref().unwrap().selected, 0);
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.commit_branch_popup.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.commit_branch_popup.as_ref().unwrap().selected, 0);
    press(&mut app, KeyCode::Char('k'), KeyModifiers::NONE);
    assert_eq!(
        app.commit_branch_popup.as_ref().unwrap().selected,
        1,
        "首项向上循环到最后一项"
    );
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert_eq!(app.commit_branch_popup.as_ref().unwrap().selected, 0);
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(app.commit_filter.is_none(), "弹窗内 f 不应打开过滤弹层");
    assert!(app.commit_branch_popup.is_some());

    // Esc 取消：弹窗关闭，选中保持 merge 提交。
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_none());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some("m0000000")
    );

    // 重开弹窗，j 选第 2 个分支后 Enter 确认跳到 b。
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_none(), "确认后关闭弹窗");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some("b0000000")
    );

    // b 只有一个子提交 m：按 k 直接跳到 m，不弹窗。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_none(), "单子提交 k 不弹窗");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some("m0000000")
    );
    // m 没有子提交：按 k 保持不动。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_none());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some("m0000000")
    );

    // 共同父 r：按 j 无父提交不动；按 k 在较新方向打开分叉弹窗（a、b）。
    app.commit_graph.select(3);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_none(), "根提交 j 不弹窗");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some("r0000000")
    );
    press(&mut app, KeyCode::Char('k'), KeyModifiers::NONE);
    {
        let popup = app
            .commit_branch_popup
            .as_ref()
            .expect("分叉节点按 k 应打开分支选择弹窗");
        assert!(!popup.older);
        assert_eq!(popup.title(), "选择要前往的分支（分叉节点）");
        assert_eq!(
            popup
                .choices
                .iter()
                .map(|c| c.commit.hash.as_str())
                .collect::<Vec<_>>(),
            vec!["a0000000", "b0000000"]
        );
        assert_eq!(popup.choices[0].lane, 0);
        assert_eq!(popup.choices[1].lane, 1);
        assert!(popup.choices.iter().all(|c| !c.is_first_parent));
    }
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some("b0000000")
    );

    // 单父提交 a 按 j 直接到 r，不弹窗。
    app.commit_graph.select(1);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_none(), "单父提交 j 不弹窗");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some("r0000000")
    );
}

/// 真实仓库线性历史：在 COMMITS 中按 j/k 跳转后立即加载目标提交详情
/// （无需按 Enter），CHANGES 与 COMMIT 更新为该提交的改动文件与 message；
/// 根提交无父候选或无选中提交时按 j 不触发新详情。
#[test]
fn commit_graph_jk_navigation_opens_commit_detail_immediately() {
    use crate::widgets::source_control::CommitDetailMode;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    std::fs::write(p.join("f.txt"), "one\n").unwrap();
    git_ok(p, &["add", "."]);
    git_ok(p, &["commit", "-q", "-m", "root commit"]);
    let root = git_stdout(p, &["rev-parse", "HEAD"]);
    std::fs::write(p.join("f.txt"), "one\ntwo\n").unwrap();
    std::fs::write(p.join("g.txt"), "g\n").unwrap();
    git_ok(p, &["add", "."]);
    git_ok(p, &["commit", "-q", "-m", "second commit"]);
    let second = git_stdout(p, &["rev-parse", "HEAD"]);
    let second_short = git_stdout(p, &["rev-parse", "--short", "HEAD"]);
    std::fs::write(p.join("f.txt"), "one\ntwo\nthree\n").unwrap();
    git_ok(p, &["add", "."]);
    git_ok(p, &["commit", "-q", "-m", "third commit"]);
    let third = git_stdout(p, &["rev-parse", "HEAD"]);
    let third_short = git_stdout(p, &["rev-parse", "--short", "HEAD"]);

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    assert!(app.commit_graph.select_hash_centered(&third));
    draw(&mut app, 110, 44);

    // 最新 third 按 j：选中父提交 second，并立即发起 second 详情加载。
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.as_str()),
        "j 选中父提交 second"
    );
    assert_eq!(
        app.status,
        format!("Loading commit {second_short}\u{2026}"),
        "j 跳转后立即加载目标提交详情"
    );
    assert!(app.git_view_job.is_some());
    assert_eq!(app.focus, Pane::Tree, "j/k 打开详情不移动键盘焦点");
    finish_git_view(&mut app, "j opens second commit detail");
    assert_eq!(app.status, format!("Showing commit {second_short}"));
    {
        let detail = app
            .source_control
            .detail
            .as_ref()
            .expect("j 后无需 Enter 即进入 second 详情");
        match &detail.mode {
            CommitDetailMode::Single { hash, short } => {
                assert_eq!(hash, &second);
                assert_eq!(short, &second_short);
            }
            other => panic!("expected Single detail, got {other:?}"),
        }
        assert_eq!(detail.messages.len(), 1);
        assert_eq!(detail.messages[0].text, "second commit");
        let paths: Vec<_> = detail.entries.iter().map(|e| e.path.as_str()).collect();
        assert!(
            paths.contains(&"f.txt") && paths.contains(&"g.txt"),
            "CHANGES 应为 second 相对父提交的改动：{paths:?}"
        );
    }

    // second 按 k：选中子提交 third，并立即把详情更新为 third 的 message/文件。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::NONE);
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(third.as_str()),
        "k 选中子提交 third"
    );
    assert_eq!(app.status, format!("Loading commit {third_short}\u{2026}"));
    finish_git_view(&mut app, "k opens third commit detail");
    assert_eq!(app.status, format!("Showing commit {third_short}"));
    {
        let detail = app
            .source_control
            .detail
            .as_ref()
            .expect("k 后无需 Enter 即进入 third 详情");
        assert_eq!(detail.messages[0].text, "third commit");
        let paths: Vec<_> = detail.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["f.txt"], "CHANGES 已从 second 更新为 third 的文件");
    }

    // 选中根提交按 j 无父候选：不移动选中、不触发新的详情加载或状态变化。
    assert!(app.commit_graph.select_hash_centered(&root));
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(root.as_str())
    );
    let status_before = app.status.clone();
    let detail_before = app
        .source_control
        .detail
        .as_ref()
        .map(|d| d.mode.short_label());
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert_eq!(app.status, status_before, "根提交按 j 不触发详情加载");
    assert_eq!(
        app.source_control
            .detail
            .as_ref()
            .map(|d| d.mode.short_label()),
        detail_before
    );
    assert!(app.git_view_job.is_none());

    // 选中 working tree（无当前提交）时 j/k 不行动、不打开详情。
    app.commit_graph.select_working_tree();
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(
        app.commit_graph.selected_working_tree(),
        "working tree 行按 j 不动"
    );
    assert_eq!(app.status, status_before);
    press(&mut app, KeyCode::Char('k'), KeyModifiers::NONE);
    assert!(
        app.commit_graph.selected_working_tree(),
        "working tree 行按 k 不动"
    );
    assert_eq!(app.status, status_before);
}

/// j 导航的父提交落在当前加载窗口之外时：把窗口上限翻倍重新加载，落地后
/// 自动继续导航到父提交并打开详情；根提交按 j 不扩图；行数小于窗口上限
/// （已加载全部历史）时缺失的父提交不再扩图、保持不动。
#[test]
fn commit_graph_j_navigation_widens_window_for_unloaded_parent() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit = |message: &str| {
        std::fs::write(p.join("f.txt"), format!("{message}\n")).unwrap();
        git_ok(p, &["add", "f.txt"]);
        git_ok(p, &["commit", "-q", "-m", message]);
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let root = commit("root");
    let second = commit("second");
    let third = commit("third");
    let fourth = commit("fourth");
    let second_short = git_stdout(p, &["rev-parse", "--short", &second]);

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    let opts = crate::git::CommitGraphOptions::default();
    app.commit_graph_options = opts.clone();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 2, &opts);
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();
    app.graph_limit = 2;
    draw(&mut app, 110, 44);

    // 窗口 2 条只加载 fourth/third；third 的父 second 在窗口外。
    assert!(app.commit_graph.select_hash_centered(&third));
    assert!(!app.commit_graph.contains_commit(&second));
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert_eq!(app.graph_limit, 4, "父提交未加载时应把窗口 2 翻倍到 4");
    assert_eq!(
        app.graph_nav_pending
            .as_ref()
            .map(|(hash, older)| (hash.as_str(), *older)),
        Some((third.as_str(), true)),
        "扩图期间应挂起本次 j 导航"
    );
    assert!(app.graph_fetch.is_some(), "扩图应触发 COMMITS 图刷新");
    settle_only_branch_graph(&mut app, "j 扩图刷新落地后继续导航");
    assert!(app.graph_nav_pending.is_none());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.as_str()),
        "扩图落地后应跳到父提交 second"
    );
    assert!(
        app.status.starts_with("Loading commit ") || app.status.contains(&second_short),
        "j 跳转后应打开 second 详情：{}",
        app.status
    );
    finish_git_view(&mut app, "j 扩图后打开父提交详情");
    assert_eq!(app.status, format!("Showing commit {second_short}"));

    // 根提交按 j：没有父提交，不扩图也不挂起。
    assert!(app.commit_graph.select_hash_centered(&root));
    let status_before = app.status.clone();
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(app.graph_nav_pending.is_none());
    assert!(app.graph_fetch.is_none() && !app.graph_refetch_queued);
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(root.as_str())
    );
    assert_eq!(app.status, status_before);

    // 已加载全部历史（行数小于窗口上限）时缺失父提交不再扩图，保持不动。
    app.graph_limit = crate::app::scm::COMMIT_GRAPH_LIMIT;
    app.commit_graph
        .set_rows(crate::git::layout_graph(crate::git::commit_graph(p, 1)));
    assert!(app.commit_graph.select_hash_centered(&fourth));
    let status_before = app.status.clone();
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(app.graph_nav_pending.is_none());
    assert!(app.graph_fetch.is_none() && !app.graph_refetch_queued);
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(fourth.as_str()),
        "已加载全部历史时父提交缺失应保持不动"
    );
    assert_eq!(app.status, status_before);
}

/// merge 提交按 j 时若有一个父提交还没加载：即使另一个父已在图中，也要先
/// 扩图把全部父提交纳入候选，再打开分支选择弹窗，不能只跳到已加载的父。
#[test]
fn commit_graph_j_navigation_waits_for_all_merge_parents_before_choosing() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit = |message: &str, file: &str| {
        std::fs::write(p.join(file), format!("{message}\n")).unwrap();
        git_ok(p, &["add", file]);
        git_ok(p, &["commit", "-q", "-m", message]);
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let root = commit("root", "root.txt");
    git_ok(p, &["checkout", "-q", "-b", "side", &root]);
    let side = commit("side", "side.txt");
    git_ok(p, &["checkout", "-q", "main"]);
    let main_tip = commit("main-tip", "main.txt");
    git_ok(p, &["merge", "--no-ff", "-q", "-m", "merge", "side"]);
    let merge = git_stdout(p, &["rev-parse", "HEAD"]);

    let commits = crate::git::commit_graph(p, 100);
    let find = |summary: &str| {
        commits
            .iter()
            .find(|c| c.summary == summary)
            .cloned()
            .unwrap_or_else(|| panic!("缺少 {summary} 提交"))
    };
    let merge_commit = find("merge");
    let main_commit = find("main-tip");

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    app.commit_graph_options = crate::git::CommitGraphOptions::default();
    app.graph_limit = 2;
    // 初始窗口只含 merge 与已加载的父 main-tip，第二父 side 缺失。
    app.commit_graph
        .set_rows(crate::git::layout_graph(vec![merge_commit, main_commit]));
    app.commit_graph.select(0);
    draw(&mut app, 110, 44);

    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert_eq!(app.graph_limit, 4);
    assert_eq!(
        app.graph_nav_pending
            .as_ref()
            .map(|(hash, older)| (hash.as_str(), *older)),
        Some((merge.as_str(), true))
    );
    settle_only_branch_graph(&mut app, "merge 父提交扩图后打开分支选择弹窗");
    assert!(app.graph_nav_pending.is_none());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(merge.as_str()),
        "打开分支选择弹窗时应保持选中 merge 提交"
    );
    assert!(app.git_view_job.is_none(), "打开分支选择弹窗不应直接打开详情");
    let popup = app
        .commit_branch_popup
        .as_ref()
        .expect("另一父提交加载后应按 merge 节点打开分支选择弹窗");
    assert!(popup.older);
    let mut choices: Vec<&str> = popup
        .choices
        .iter()
        .map(|c| c.commit.hash.as_str())
        .collect();
    choices.sort_unstable();
    let mut expected = vec![main_tip.as_str(), side.as_str()];
    expected.sort_unstable();
    assert_eq!(choices, expected, "弹窗应列出全部两个父提交");
}

/// j 导航一次扩图仍没覆盖到父提交时继续翻倍，直到找到父提交；刷新落地前
/// 用户改选其它提交则丢弃挂起导航；没有选中提交时直接清掉挂起。
#[test]
fn commit_graph_j_navigation_keeps_widening_and_drops_changed_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit_dated = |message: &str, file: &str, ts: i64| {
        std::fs::write(p.join(file), format!("{message}\n")).unwrap();
        git_ok(p, &["add", file]);
        let date = format!("@{ts} +0000");
        let mut cmd = crate::test_git::test_git(p);
        cmd.env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .args(["commit", "-q", "-m", message]);
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "git commit {message}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let root = commit_dated("root", "root.txt", 1_700_000_000);
    for idx in 1..=4 {
        commit_dated(&format!("main-{idx}"), "f.txt", 1_700_000_000 + idx * 60);
    }
    git_ok(p, &["checkout", "-q", "-b", "topic", &root]);
    let topic = commit_dated("topic", "topic.txt", 1_700_000_600);
    let root_short = git_stdout(p, &["rev-parse", "--short", &root]);

    let opts = crate::git::CommitGraphOptions::default();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 2, &opts);
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].hash, topic, "最新 tip 应是 topic 提交");
    assert!(
        !commits.iter().any(|c| c.hash == root),
        "初始窗口 2 条不应包含 root 父提交"
    );

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    app.commit_graph_options = opts.clone();
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();
    app.graph_limit = 2;
    draw(&mut app, 110, 44);

    // 2 -> 4 仍没加载到 root（完整历史 6 条），应继续翻倍到 8 后跳到 root。
    app.commit_graph.select(0);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert_eq!(app.graph_limit, 4);
    settle_only_branch_graph(&mut app, "连续翻倍扩图直到父提交 root 加载");
    assert_eq!(app.graph_limit, 8, "一次扩图不够时应继续翻倍到 8");
    assert!(app.graph_nav_pending.is_none());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(root.as_str()),
        "最终应跳到父提交 root"
    );
    finish_git_view(&mut app, "连续扩图后打开 root 详情");
    assert_eq!(app.status, format!("Showing commit {root_short}"));

    // 刷新落地前用户改选其它提交：丢弃挂起导航，不覆盖用户新的选中。
    let (commits, branches) = crate::git::commit_graph_with_options(p, 2, &opts);
    app.graph_limit = 2;
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.commit_graph.select(0);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(app.graph_nav_pending.is_some());
    app.commit_graph.select(1);
    let chosen = app
        .commit_graph
        .selected_commit()
        .map(|c| c.hash.clone())
        .expect("选中窗口第 2 行");
    settle_only_branch_graph(&mut app, "挂起期间用户改选其它提交");
    assert!(app.graph_nav_pending.is_none(), "改选提交后应丢弃挂起导航");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(chosen.as_str()),
        "用户新的选中不应被挂起导航覆盖"
    );
    assert_eq!(app.graph_limit, 4);

    // 没有选中提交（working tree）时挂起导航直接清理。
    app.graph_nav_pending = Some((topic.clone(), true));
    app.commit_graph.select_working_tree();
    app.continue_pending_graph_navigation();
    assert!(app.graph_nav_pending.is_none());
}

/// 真实仓库线性历史：COMMITS 中方向键 ↑/↓、PageUp/PageDown、Home/End 移动
/// 选中后立即像鼠标点击一样更新 CHANGES 与 COMMIT（无需 Enter）；选中
/// working tree 行关闭详情回到工作区；选择未变化或到边界时不重复发起加载。
#[test]
fn commit_graph_arrow_navigation_opens_commit_detail_immediately() {
    use crate::widgets::source_control::CommitDetailMode;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    std::fs::write(p.join("f.txt"), "one\n").unwrap();
    git_ok(p, &["add", "."]);
    git_ok(p, &["commit", "-q", "-m", "root commit"]);
    let root = git_stdout(p, &["rev-parse", "HEAD"]);
    let root_short = git_stdout(p, &["rev-parse", "--short", "HEAD"]);
    std::fs::write(p.join("f.txt"), "one\ntwo\n").unwrap();
    git_ok(p, &["add", "."]);
    git_ok(p, &["commit", "-q", "-m", "second commit"]);
    let second = git_stdout(p, &["rev-parse", "HEAD"]);
    let second_short = git_stdout(p, &["rev-parse", "--short", "HEAD"]);
    std::fs::write(p.join("g.txt"), "g\n").unwrap();
    git_ok(p, &["add", "."]);
    git_ok(p, &["commit", "-q", "-m", "third commit"]);
    let third = git_stdout(p, &["rev-parse", "HEAD"]);
    let third_short = git_stdout(p, &["rev-parse", "--short", "HEAD"]);

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    assert!(app.commit_graph.select_hash_centered(&third));
    draw(&mut app, 110, 44);
    assert!(
        app.commit_graph.page() >= 3,
        "COMMITS 可见区应跨过 3 行（行数 {}）以便验证 PageUp/PageDown",
        app.commit_graph.page()
    );

    let assert_single = |app: &App, hash: &str, short: &str, message: &str, paths: &[&str]| {
        let detail = app
            .source_control
            .detail
            .as_ref()
            .unwrap_or_else(|| panic!("{short} 应已打开详情"));
        match &detail.mode {
            CommitDetailMode::Single {
                hash: got_hash,
                short: got_short,
            } => {
                assert_eq!(got_hash, hash);
                assert_eq!(got_short, short);
            }
            other => panic!("expected Single detail for {short}, got {other:?}"),
        }
        assert_eq!(detail.messages.len(), 1);
        assert_eq!(detail.messages[0].text, message);
        let got_paths: Vec<_> = detail.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(got_paths.as_slice(), paths, "CHANGES 文件应随选中提交更新");
    };

    // ↓：third -> second，立即加载 second 详情。
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.as_str())
    );
    assert_eq!(app.status, format!("Loading commit {second_short}\u{2026}"));
    assert!(app.git_view_job.is_some(), "方向键移动选中后应立即加载详情");
    finish_git_view(&mut app, "Down opens second commit detail");
    assert_eq!(app.status, format!("Showing commit {second_short}"));
    assert_single(&app, &second, &second_short, "second commit", &["f.txt"]);

    // ↓：second -> root，立即加载 root 详情。
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.status, format!("Loading commit {root_short}\u{2026}"));
    finish_git_view(&mut app, "Down opens root commit detail");
    assert_single(&app, &root, &root_short, "root commit", &["f.txt"]);

    // 已在最后一行再按 ↓：选中不变，不重新加载。
    let status_before = app.status.clone();
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.status, status_before);
    assert!(app.git_view_job.is_none());

    // ↑：root -> second，立即更新。
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.status, format!("Loading commit {second_short}\u{2026}"));
    finish_git_view(&mut app, "Up opens second commit detail");
    assert_single(&app, &second, &second_short, "second commit", &["f.txt"]);

    // PageUp：second -> working tree，关闭详情回到工作区。
    press(&mut app, KeyCode::PageUp, KeyModifiers::NONE);
    assert!(
        app.commit_graph.selected_working_tree(),
        "PageUp 应选中 working tree 行"
    );
    assert!(
        app.source_control.detail.is_none(),
        "working tree 应关闭详情"
    );
    assert_eq!(app.status, "Showing working changes");
    assert!(app.git_view_job.is_none());

    // PageDown：working tree -> 最后提交 root，立即加载详情。
    press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
    assert_eq!(app.status, format!("Loading commit {root_short}\u{2026}"));
    finish_git_view(&mut app, "PageDown opens root commit detail");
    assert_single(&app, &root, &root_short, "root commit", &["f.txt"]);

    // Home：选 working tree 关闭详情；End：选最后提交立即打开详情。
    press(&mut app, KeyCode::Home, KeyModifiers::NONE);
    assert!(app.commit_graph.selected_working_tree());
    assert!(app.source_control.detail.is_none());
    assert_eq!(app.status, "Showing working changes");
    press(&mut app, KeyCode::End, KeyModifiers::NONE);
    assert_eq!(app.status, format!("Loading commit {root_short}\u{2026}"));
    finish_git_view(&mut app, "End opens root commit detail");
    assert_single(&app, &root, &root_short, "root commit", &["f.txt"]);

    // PageUp：root -> working tree 关闭详情；PageDown 到 commit 后
    // PageDown 再从 commit 到最后的 root 立即更新。
    press(&mut app, KeyCode::PageUp, KeyModifiers::NONE);
    assert!(app.commit_graph.selected_working_tree());
    assert!(app.source_control.detail.is_none());
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.status, format!("Loading commit {third_short}\u{2026}"));
    finish_git_view(&mut app, "Down from working tree opens third detail");
    assert_single(&app, &third, &third_short, "third commit", &["g.txt"]);
    press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
    assert_eq!(app.status, format!("Loading commit {root_short}\u{2026}"));
    finish_git_view(&mut app, "PageDown from third opens root detail");
    assert_single(&app, &root, &root_short, "root commit", &["f.txt"]);

    // 从 root 按 ↑ 到 second 立即加载；再按 ↑ 到 third（最新提交）立即
    // 加载；再按 ↑ 到 working tree 行关闭详情；working tree 行再按 ↑ 不处理。
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.status, format!("Loading commit {second_short}\u{2026}"));
    finish_git_view(&mut app, "Up opens second after root");
    assert_single(&app, &second, &second_short, "second commit", &["f.txt"]);
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.status, format!("Loading commit {third_short}\u{2026}"));
    finish_git_view(&mut app, "Up opens third commit detail");
    assert_single(&app, &third, &third_short, "third commit", &["g.txt"]);
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert!(app.commit_graph.selected_working_tree());
    assert!(app.source_control.detail.is_none());
    assert_eq!(app.status, "Showing working changes");
    let status_before = app.status.clone();
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert!(app.commit_graph.selected_working_tree());
    assert_eq!(app.status, status_before);
    assert!(app.git_view_job.is_none());
}

/// 历史详情只读消息框因框高/滚动只显示部分消息时，鼠标悬停 tips 返回完整
/// 消息（含被裁掉的后续行）；退出详情后提示关闭且不再命中。
#[test]
fn commit_detail_message_box_hover_shows_full_message_and_clears_on_close() {
    use crossterm::event::MouseEventKind;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    std::fs::write(p.join("f.txt"), "one\n").unwrap();
    git_ok(p, &["add", "."]);
    git_ok(p, &["commit", "-q", "-m", "first commit"]);
    let body: String = (1..=8)
        .map(|i| format!("line {i:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(p.join("f.txt"), "one\ntwo\n").unwrap();
    git_ok(p, &["add", "."]);
    git_ok(
        p,
        &["commit", "-q", "-m", "long subject", "-m", body.as_str()],
    );
    let head = git_stdout(p, &["rev-parse", "HEAD"]);
    let head_short = git_stdout(p, &["rev-parse", "--short", "HEAD"]);

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    assert!(app.commit_graph.select_hash_centered(&head));
    app.open_commit_detail(&head, &head_short);
    finish_git_view(&mut app, "open long-message commit detail");
    // 强制只读消息框只显示 2 行内容，使消息后几行在框内不可见。
    app.source_control.detail_message_rows = Some(2);
    draw(&mut app, 110, 44);
    let screen = draw_screen(&mut app, 110, 44);
    assert!(screen.contains("long subject"), "{screen}");
    assert!(
        !screen.contains("line 08"),
        "被框高裁掉的消息行不应直接显示：{screen}"
    );

    let expected_message = format!("long subject\n\n{body}");
    let input = app.source_control.last_input_area;
    let (x, y) = (input.x + 2, input.y + 1);
    assert_eq!(
        app.source_control_message_hint_at(x, y).as_deref(),
        Some(expected_message.as_str()),
        "详情只读消息框应提供完整消息提示"
    );
    assert_eq!(
        app.ui_tooltip_text_at(x, y).as_deref(),
        Some(expected_message.as_str()),
        "ui_tooltip_text_at 应优先返回完整的 COMMIT 消息提示"
    );

    // 真实鼠标 Moved 停留到期后生成多行 hover tips，包含全部消息行。
    app.handle_mouse(mouse(MouseEventKind::Moved, x, y));
    assert_eq!(
        app.ui_tooltip_label.as_deref(),
        Some(expected_message.as_str()),
        "鼠标移到消息框应记录完整消息为待显示提示"
    );
    std::thread::sleep(HOVER_DELAY + std::time::Duration::from_millis(20));
    assert!(app.poll_ui_tooltip(), "停留到期后应弹出消息框全文 tips");
    let popup = app.ui_tooltip.as_ref().expect("COMMIT 消息框 tips 已生成");
    assert!(!popup.compact, "多行消息 tips 应使用完整弹层");
    assert_eq!(popup.lines.join("\n"), expected_message);

    // 退出详情立刻收起旧提示，且不再命中消息框提示。
    app.close_commit_detail();
    assert!(app.ui_tooltip.is_none(), "退出详情应清掉 COMMIT 消息 tips");
    assert!(app.source_control_message_hint_at(x, y).is_none());
}

/// 真实仓库 merge 历史：merge 节点按 j 打开分支弹窗，确认跳转到分支提交
/// 后立即打开该提交详情；Esc 取消弹窗不选中、不加载新详情。
#[test]
fn commit_graph_branch_confirm_opens_target_detail_and_cancel_keeps_detail() {
    use crate::widgets::source_control::CommitDetailMode;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    std::fs::write(p.join("f.txt"), "root\n").unwrap();
    git_ok(p, &["add", "."]);
    git_ok(p, &["commit", "-q", "-m", "root commit"]);
    git_ok(p, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(p.join("feature.txt"), "feat\n").unwrap();
    git_ok(p, &["add", "."]);
    git_ok(p, &["commit", "-q", "-m", "FEAT"]);
    let feat = git_stdout(p, &["rev-parse", "HEAD"]);
    let feat_short = git_stdout(p, &["rev-parse", "--short", "HEAD"]);
    git_ok(p, &["checkout", "-q", "main"]);
    std::fs::write(p.join("f.txt"), "main\n").unwrap();
    git_ok(p, &["add", "."]);
    git_ok(p, &["commit", "-q", "-m", "MAIN"]);
    git_ok(p, &["merge", "--no-ff", "-m", "MERGE", "feature"]);
    let merge = git_stdout(p, &["rev-parse", "HEAD"]);

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    assert!(app.commit_graph.select_hash_centered(&merge));
    draw(&mut app, 110, 44);

    // merge 按 j 弹出两个父分支；用 j 选到 feature 侧后 Enter 确认。
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    let feat_choice = {
        let popup = app
            .commit_branch_popup
            .as_ref()
            .expect("merge 节点按 j 打开分支弹窗");
        assert_eq!(popup.choices.len(), 2);
        popup
            .choices
            .iter()
            .position(|c| c.commit.hash == feat)
            .expect("分支弹窗包含 feature 提交")
    };
    while app.commit_branch_popup.as_ref().unwrap().selected != feat_choice {
        press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    }
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_none());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(feat.as_str()),
        "确认分支后选中 FEAT"
    );
    assert_eq!(
        app.status,
        format!("Loading commit {feat_short}\u{2026}"),
        "确认分支后立即加载 FEAT 详情"
    );
    finish_git_view(&mut app, "branch confirm opens FEAT detail");
    assert_eq!(app.status, format!("Showing commit {feat_short}"));
    {
        let detail = app
            .source_control
            .detail
            .as_ref()
            .expect("确认分支后无需 Enter 即进入 FEAT 详情");
        match &detail.mode {
            CommitDetailMode::Single { hash, .. } => assert_eq!(hash, &feat),
            other => panic!("expected Single detail, got {other:?}"),
        }
        assert_eq!(detail.messages[0].text, "FEAT");
        let paths: Vec<_> = detail.entries.iter().map(|e| e.path.as_str()).collect();
        assert!(paths.contains(&"feature.txt"), "{paths:?}");
    }

    // 重新选中 MERGE 打开弹窗后 Esc 取消：选中停在新选的 MERGE，但旧详情
    // （FEAT）与状态不变，不发起新的详情加载。
    assert!(app.commit_graph.select_hash_centered(&merge));
    let status_before = app.status.clone();
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_some());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_none(), "Esc 关闭分支弹窗");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(merge.as_str()),
        "取消弹窗不跳转"
    );
    assert_eq!(app.status, status_before, "取消弹窗不触发详情加载");
    assert!(app.git_view_job.is_none());
    assert_eq!(
        app.source_control
            .detail
            .as_ref()
            .map(|d| d.mode.short_label()),
        Some(feat_short.clone()),
        "取消弹窗保持原有 FEAT 详情"
    );
}

#[test]
fn commit_graph_branch_popup_mouse_controls_and_popup_cleanup() {
    let (_tmp, mut app) = commit_filter_app();
    install_commit_nav_graph(&mut app);
    app.commit_graph.select(0);
    draw(&mut app, 110, 44);

    // 打开弹窗并渲染以填充命中区域。
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    draw(&mut app, 110, 44);
    let (second_rect, cancel_rect, confirm_rect) = {
        let popup = app.commit_branch_popup.as_ref().unwrap();
        assert_eq!(popup.last_choice_rects.len(), 2);
        (
            popup.last_choice_rects[1].1,
            popup.last_cancel,
            popup.last_confirm,
        )
    };
    assert_ne!(cancel_rect, Rect::default());
    assert_ne!(confirm_rect, Rect::default());

    // 点击第 2 张卡片切换选中；点击取消按钮关闭且不改选中。
    left_click(
        &mut app,
        second_rect.x + second_rect.width / 2,
        second_rect.y + 1,
    );
    assert_eq!(app.commit_branch_popup.as_ref().unwrap().selected, 1);
    left_click(
        &mut app,
        cancel_rect.x + cancel_rect.width / 2,
        cancel_rect.y,
    );
    assert!(app.commit_branch_popup.is_none(), "点击取消关闭弹窗");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some("m0000000")
    );

    // 重新打开，点击第 2 张卡片后点击确认跳转按钮：跳到 b。
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    draw(&mut app, 110, 44);
    left_click(
        &mut app,
        second_rect.x + second_rect.width / 2,
        second_rect.y + 1,
    );
    let confirm_rect = app.commit_branch_popup.as_ref().unwrap().last_confirm;
    left_click(
        &mut app,
        confirm_rect.x + confirm_rect.width / 2,
        confirm_rect.y,
    );
    assert!(app.commit_branch_popup.is_none(), "点击确认跳转关闭弹窗");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some("b0000000")
    );
    assert_eq!(
        app.status, "Loading commit b000000\u{2026}",
        "点击确认跳转也像 j/k 一样立即加载目标提交详情"
    );
    assert!(app.git_view_job.is_some());

    // 点击弹窗外部关闭，不改选中。
    app.commit_graph.select(0);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    draw(&mut app, 110, 44);
    left_click(&mut app, 0, 0);
    assert!(app.commit_branch_popup.is_none(), "点击弹窗外部关闭弹窗");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some("m0000000")
    );

    // 滚轮在候选项之间循环移动。
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    draw(&mut app, 110, 44);
    let rect = app.commit_branch_popup.as_ref().unwrap().last_rect;
    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::ScrollDown,
        rect.x + rect.width / 2,
        rect.y + rect.height / 2,
    ));
    assert_eq!(app.commit_branch_popup.as_ref().unwrap().selected, 1);
    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::ScrollUp,
        rect.x + rect.width / 2,
        rect.y + rect.height / 2,
    ));
    assert_eq!(app.commit_branch_popup.as_ref().unwrap().selected, 0);

    // 打开过滤/设置弹层或切仓库时互斥清理分支弹窗。
    app.open_commit_filter_popup();
    assert!(
        app.commit_branch_popup.is_none(),
        "打开过滤弹层应关闭分支弹窗"
    );
    assert!(app.commit_filter.is_some());
    app.close_commit_filter_popup();

    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_some());
    app.open_commit_settings_popup();
    assert!(
        app.commit_branch_popup.is_none(),
        "打开设置弹层应关闭分支弹窗"
    );
    assert!(app.commit_settings.is_some());
    app.close_commit_settings_popup();

    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_some());
    app.reset_commit_graph_filter();
    assert!(
        app.commit_branch_popup.is_none(),
        "换仓库/重置过滤应关闭分支弹窗"
    );

    // 离开 Source Control 绘制时清理仍打开的分支弹窗。
    app.set_sidebar_view(SidebarView::SourceControl);
    app.show_tree = true;
    install_commit_nav_graph(&mut app);
    app.commit_graph.select(0);
    app.source_control.keys = KeyStop::Commits;
    draw(&mut app, 110, 44);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(app.commit_branch_popup.is_some());
    app.set_sidebar_view(SidebarView::Explorer);
    app.show_tree = true;
    let screen = draw_screen(&mut app, 110, 44);
    assert!(
        app.commit_branch_popup.is_none(),
        "离开 Source Control 后关闭分支弹窗"
    );
    assert!(
        !screen.contains('\u{2387}'),
        "屏幕不应残留分支弹窗：\n{screen}"
    );
}

/// j/k 导航后的选中提交固定在 COMMITS 可见区垂直居中：中段正常居中，
/// 导航到历史末尾的根提交时下方留白、不贴最后一行。
#[test]
fn commit_graph_jk_navigation_centers_selected_commit_including_tail() {
    let (_tmp, mut app) = commit_filter_app();
    let commits: Vec<_> = (0..40)
        .map(|i| {
            let hash = format!("c{i:06}");
            let parent = format!("c{:06}", i + 1);
            if i == 39 {
                commit_nav_graph_commit(&hash, &[], &format!("C{i}"))
            } else {
                commit_nav_graph_commit(&hash, &[&parent], &format!("C{i}"))
            }
        })
        .collect();
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.source_control.keys = KeyStop::Commits;

    // 中段：c20 按 j 到 c21，选中行位于可见区正中。
    app.commit_graph.select(20);
    draw(&mut app, 110, 44);
    let view = app.commit_graph.viewport_commit_rows();
    assert!(view >= 4, "COMMITS 应显示可滚动可见区，实际高度 {view}");
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    draw(&mut app, 110, 44);
    let view = app.commit_graph.viewport_commit_rows();
    assert_eq!(app.commit_graph.selected_row(), Some(21));
    assert_eq!(
        app.commit_graph.scroll_offset(),
        21 - view / 2,
        "中段选中行应居中"
    );

    // 尾部：c38 按 j 到根 c39，居中滚动越过正常最大滚动，下方留白。
    app.commit_graph.select(38);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    draw(&mut app, 110, 44);
    let view = app.commit_graph.viewport_commit_rows();
    assert_eq!(app.commit_graph.selected_row(), Some(39));
    assert_eq!(
        app.commit_graph.scroll_offset(),
        39 - view / 2,
        "尾部署中不留最后一行"
    );
    assert!(
        app.commit_graph.scroll_offset() > 40 - view,
        "尾部署中应越过正常最大滚动：scroll={} max={}",
        app.commit_graph.scroll_offset(),
        40 - view
    );
}

/// 包含多个分支指向同一提交、远端跟踪分支、merge 提交与一个仅 tag 可达
/// 提交的仓库；返回临时目录与仅 tag 可达提交的完整 hash。
fn only_branch_repo() -> (tempfile::TempDir, String) {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit = |message: &str, file: &str| {
        std::fs::write(p.join(file), format!("{message}\n")).unwrap();
        assert!(git_succeeds(p, &["add", "."]));
        assert!(git_succeeds(p, &["commit", "-qm", message]));
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let base = commit("BASE", "base.txt");
    assert!(git_succeeds(p, &["checkout", "-qb", "tagtmp", &base]));
    let tag1 = commit("TAG1", "tag1.txt");
    assert!(git_succeeds(p, &["tag", "v-tag1", &tag1]));
    assert!(git_succeeds(p, &["checkout", "-q", "main"]));
    assert!(git_succeeds(p, &["branch", "-D", "tagtmp"]));
    let main1 = commit("MAIN1", "main.txt");
    assert!(git_succeeds(p, &["branch", "release", &main1]));
    assert!(git_succeeds(p, &["checkout", "-qb", "side", &base]));
    commit("SIDE", "side.txt");
    assert!(git_succeeds(p, &["checkout", "-q", "main"]));
    assert!(git_succeeds(
        p,
        &["merge", "-q", "--no-ff", "-m", "MERGE", "side"]
    ));
    let merge = git_stdout(p, &["rev-parse", "HEAD"]);
    assert!(git_succeeds(p, &["checkout", "-q", "side"]));
    commit("STIP", "side_tip.txt");
    assert!(git_succeeds(p, &["checkout", "-qb", "other", &base]));
    commit("OTHER", "other.txt");
    assert!(git_succeeds(p, &["checkout", "-qb", "remtmp", &base]));
    let remote_only = commit("REM", "remote.txt");
    assert!(git_succeeds(
        p,
        &["update-ref", "refs/remotes/o/main", &merge]
    ));
    assert!(git_succeeds(
        p,
        &["update-ref", "refs/remotes/o/remote", &remote_only]
    ));
    assert!(git_succeeds(p, &["checkout", "-q", "main"]));
    assert!(git_succeeds(p, &["branch", "-D", "remtmp"]));
    (tmp, tag1)
}

/// 等待右键过滤动作触发的 COMMITS 图后台刷新落地并更新面板。
fn settle_only_branch_graph(app: &mut App, what: &str) {
    assert!(
        app.graph_fetch.is_some() || app.graph_refetch_queued,
        "{what} 应触发 COMMITS 图刷新"
    );
    crate::test_budget::await_spawned(std::time::Duration::from_secs(10), what, || {
        app.sync_explorer_panels();
        std::thread::sleep(std::time::Duration::from_millis(10));
        app.graph_fetch.is_none() && !app.graph_refetch_queued
    });
}

/// 构造 `Show Only This Commit's Branch (...)` 菜单标签：括号内是按分支列表
/// 从新到旧排列的 expected 分支名。`expected` 为空时没有括号后缀。
fn show_only_branch_label(app: &App, expected: &[&str]) -> String {
    use std::collections::BTreeSet;
    if expected.is_empty() {
        return String::from("Show Only This Commit's Branch");
    }
    let wanted: BTreeSet<&str> = expected.iter().copied().collect();
    let mut names: Vec<String> = app
        .commit_graph_branches
        .iter()
        .map(|b| b.name.clone())
        .filter(|name| wanted.contains(name.as_str()))
        .collect();
    assert_eq!(
        names.len(),
        wanted.len(),
        "缓存的分支列表缺少期望分支：{expected:?}，实际 {names:?}"
    );
    for name in &wanted {
        if !names.iter().any(|n| n == name) {
            names.push((*name).to_string());
        }
    }
    format!("Show Only This Commit's Branch ({})", names.join(", "))
}

/// 解析状态栏“Showing only branch(es)”里的分支名集合，便于不依赖分支列表
/// 顺序（同一秒提交时按名字排序）断言。
fn showing_only_branch_names(status: &str) -> Option<std::collections::BTreeSet<String>> {
    use std::collections::BTreeSet;
    if let Some(name) = status.strip_prefix("Showing only branch ") {
        return Some(BTreeSet::from([name.to_string()]));
    }
    status.strip_prefix("Showing only branches: ").map(|rest| {
        rest.split(", ")
            .map(ToString::to_string)
            .collect::<BTreeSet<String>>()
    })
}

/// 右键后从菜单选择“只显示当前 commit 所在分支”，并校验菜单标签括号里的
/// 分支列表与期望一致。
fn pick_show_only_branch_menu(app: &mut App, expected: &[&str]) {
    let label = show_only_branch_label(app, expected);
    pick_commit_menu(app, None, &label);
}

/// 右键菜单“Show Only This Commit's Branch”：只列当前图中画出的相关分支
/// （分支 tip 的第一父链经过该提交，merge 提交还包含合入侧父提交所在线的
/// 源分支）；不在当前图上的分支不管。过滤后只显示这些分支，只有 tag 可达
/// 的提交提示无分支、不改过滤；成功应用过滤还会重置 j 导航扩图窗口与挂起。
#[test]
fn commit_graph_menu_show_only_branch_filters_current_graph_lines() {
    use std::collections::BTreeSet;
    let (tmp, tag1) = only_branch_repo();
    let p = tmp.path();
    let main1_hash = git_stdout(p, &["rev-parse", "release"]);
    let merge_hash = git_stdout(p, &["rev-parse", "main"]);
    let other_hash = git_stdout(p, &["rev-parse", "other"]);
    let mut app = commit_graph_app(p);
    let opts = crate::git::CommitGraphOptions::default();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 100, &opts);
    app.commit_graph_options = opts;
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();
    assert!(app.commit_graph.select_hash_centered(&main1_hash));
    draw(&mut app, 110, 44);
    for summary in [
        "BASE", "TAG1", "MAIN1", "SIDE", "MERGE", "STIP", "OTHER", "REM",
    ] {
        assert!(commits_show(&mut app, summary), "初始图应显示 {summary}");
    }

    // 1. 仅 tag 可达的提交：没有分支历史包含它，提示且不改变过滤、不触发刷新。
    right_click_commit(&mut app, "TAG1");
    pick_show_only_branch_menu(&mut app, &[]);
    let short = app
        .status
        .strip_prefix("No branch at ")
        .unwrap_or_else(|| panic!("应提示没有分支包含该提交：{}", app.status));
    assert!(
        !short.is_empty() && tag1.starts_with(short),
        "提示应带该提交短 hash：{}",
        app.status
    );
    assert!(app.commit_graph_options.unselected.is_empty());
    assert!(!app.commit_graph.filter_active());
    assert!(
        app.graph_fetch.is_none() && !app.graph_refetch_queued,
        "无分支包含不应触发图刷新"
    );

    // 2. MAIN1 是 release 的 tip，同时也在 main/o/main 历史中：三个包含分支
    //    全部列出并选中；过滤后显示三条分支历史（含 MERGE 与合入的 SIDE），
    //    side 后来前进的 STIP 以及 other/o/remote 独有提交消失。
    app.graph_limit = 800;
    app.graph_nav_pending = Some(("deadbeefdeadbeef".to_string(), true));
    app.graph_center_pending = Some(("deadbeefdeadbeef".to_string(), None));
    right_click_commit(&mut app, "MAIN1");
    pick_show_only_branch_menu(&mut app, &["main", "o/main", "release"]);
    settle_only_branch_graph(&mut app, "过滤包含 MAIN1 的 main/o/main/release");
    let expected: BTreeSet<String> = app
        .commit_graph_branches
        .iter()
        .filter(|b| !matches!(b.name.as_str(), "main" | "o/main" | "release"))
        .map(|b| b.name.clone())
        .collect();
    assert_eq!(app.commit_graph_options.unselected, expected);
    assert!(app.commit_graph.filter_active());
    assert_eq!(
        app.commit_graph.filter_names().iter().cloned().collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "main".to_string(),
            "o/main".to_string(),
            "release".to_string(),
        ])
    );
    assert_eq!(
        showing_only_branch_names(&app.status),
        Some(BTreeSet::from([
            "main".to_string(),
            "o/main".to_string(),
            "release".to_string(),
        ]))
    );
    assert_eq!(
        app.graph_limit,
        crate::app::scm::COMMIT_GRAPH_LIMIT,
        "分支过滤后应恢复默认加载窗口"
    );
    assert!(
        app.graph_nav_pending.is_none(),
        "分支过滤后应丢弃挂起的 j 导航"
    );
    assert!(
        app.graph_center_pending.is_none(),
        "过滤刷新落地后应完成居中恢复并清掉挂起"
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(main1_hash.as_str()),
        "过滤后当前选中的 MAIN1 应继续被选中"
    );
    for shown in ["MERGE", "SIDE", "MAIN1", "BASE"] {
        assert!(
            commits_show(&mut app, shown),
            "包含 MAIN1 的分支历史应显示 {shown}"
        );
    }
    for hidden in ["STIP", "OTHER", "REM"] {
        assert!(
            !commits_show(&mut app, hidden),
            "未包含 MAIN1 的分支独有提交 {hidden} 应消失"
        );
    }
    assert!(
        commit_refs(&mut app, "MAIN1")
            .iter()
            .any(|r| r == "release"),
        "release 分支徽标应保留"
    );

    // 3. 在已过滤状态右键共享祖先 BASE：菜单只列出当前图上画出的三个分支
    //    （side/other/o/remote 虽然历史也包含 BASE，但已被过滤不在当前图
    //    上，不再列出也不被恢复）；点击后仍只显示这三个分支。
    right_click_commit(&mut app, "BASE");
    pick_show_only_branch_menu(&mut app, &["main", "o/main", "release"]);
    settle_only_branch_graph(&mut app, "过滤状态下右键 BASE 只列图上分支");
    let expected: BTreeSet<String> = app
        .commit_graph_branches
        .iter()
        .filter(|b| !matches!(b.name.as_str(), "main" | "o/main" | "release"))
        .map(|b| b.name.clone())
        .collect();
    assert_eq!(app.commit_graph_options.unselected, expected);
    assert!(app.commit_graph.filter_active());
    assert_eq!(
        showing_only_branch_names(&app.status),
        Some(BTreeSet::from([
            "main".to_string(),
            "o/main".to_string(),
            "release".to_string(),
        ]))
    );
    for shown in ["MERGE", "SIDE", "MAIN1", "BASE"] {
        assert!(
            commits_show(&mut app, shown),
            "过滤状态选中 BASE 后应仍显示 {shown}"
        );
    }
    for hidden in ["STIP", "OTHER", "REM"] {
        assert!(
            !commits_show(&mut app, hidden),
            "不在当前图上的分支独有提交 {hidden} 不应被带回"
        );
    }

    // 恢复全量图，继续单分支场景。
    app.commit_graph_options.unselected.clear();
    app.sync_commit_graph_header();
    app.refresh_commit_graph();
    settle_only_branch_graph(&mut app, "恢复全量图以检查 OTHER");

    // 4. 单分支独占提交 OTHER：只选中 other，其他本地/远端全进未选集合。
    right_click_commit(&mut app, "OTHER");
    pick_show_only_branch_menu(&mut app, &["other"]);
    settle_only_branch_graph(&mut app, "过滤 other 分支");
    let expected: BTreeSet<String> = app
        .commit_graph_branches
        .iter()
        .filter(|b| b.name != "other")
        .map(|b| b.name.clone())
        .collect();
    assert_eq!(app.commit_graph_options.unselected, expected);
    assert_eq!(app.status, "Showing only branch other");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(other_hash.as_str()),
        "动作前选中的 MAIN1 被过滤掉时应退回菜单目标提交 OTHER 并选中"
    );
    assert!(commits_show(&mut app, "OTHER"));
    assert!(commits_show(&mut app, "BASE"));
    for hidden in ["MAIN1", "MERGE", "SIDE", "STIP", "REM"] {
        assert!(
            !commits_show(&mut app, hidden),
            "只显示 other 时不应出现 {hidden}"
        );
    }

    // 恢复全量图。
    app.commit_graph_options.unselected.clear();
    app.sync_commit_graph_header();
    app.refresh_commit_graph();
    settle_only_branch_graph(&mut app, "恢复全量图以检查 SIDE 与 MERGE");

    // 5. SIDE 是已合入 main 的历史中间提交：当前图中它画在 side 分支线上
    //    （side tip STIP 的第一父链经过 SIDE），菜单只列图上这条线的
    //    side；点击后只显示 side 分支历史，main/o/main 也不在图上。
    right_click_commit(&mut app, "SIDE");
    pick_show_only_branch_menu(&mut app, &["side"]);
    settle_only_branch_graph(&mut app, "过滤 SIDE 所在分支线 side");
    let expected: BTreeSet<String> = app
        .commit_graph_branches
        .iter()
        .filter(|b| b.name != "side")
        .map(|b| b.name.clone())
        .collect();
    assert_eq!(app.commit_graph_options.unselected, expected);
    assert!(app.commit_graph.filter_active());
    assert_eq!(
        showing_only_branch_names(&app.status),
        Some(BTreeSet::from(["side".to_string()]))
    );
    for shown in ["STIP", "SIDE", "BASE"] {
        assert!(
            commits_show(&mut app, shown),
            "只显示 side 线分支时应显示 {shown}"
        );
    }
    for hidden in ["MERGE", "MAIN1", "OTHER", "REM"] {
        assert!(
            !commits_show(&mut app, hidden),
            "不在 side 分支线上的提交 {hidden} 应消失"
        );
    }

    // 恢复全量图，继续多个分支包含同一 tip 提交 MERGE 的场景。
    app.commit_graph_options.unselected.clear();
    app.sync_commit_graph_header();
    app.refresh_commit_graph();
    settle_only_branch_graph(&mut app, "恢复全量图以检查 MERGE");
    assert!(app.commit_graph.select_hash_centered(&merge_hash));
    draw(&mut app, 110, 44);

    // 6. 提交 MERGE 所在行画着主线（main/o/main）和合入的 side 分支线：
    //    菜单按当前图列出 (side, main, o/main)，过滤后三者历史都保留（含
    //    side 分支新的 STIP），other/o/remote 独有提交消失。
    right_click_commit(&mut app, "MERGE");
    pick_show_only_branch_menu(&mut app, &["main", "o/main", "side"]);
    settle_only_branch_graph(&mut app, "过滤 MERGE 相关分支 side/main/o/main");
    let expected: BTreeSet<String> = app
        .commit_graph_branches
        .iter()
        .filter(|b| !matches!(b.name.as_str(), "main" | "o/main" | "side"))
        .map(|b| b.name.clone())
        .collect();
    assert_eq!(app.commit_graph_options.unselected, expected);
    assert!(app.commit_graph.filter_active());
    assert_eq!(
        showing_only_branch_names(&app.status),
        Some(BTreeSet::from([
            "main".to_string(),
            "o/main".to_string(),
            "side".to_string(),
        ]))
    );
    for shown in ["MERGE", "SIDE", "MAIN1", "STIP", "BASE"] {
        assert!(
            commits_show(&mut app, shown),
            "MERGE 相关分支历史应显示 {shown}"
        );
    }
    for hidden in ["OTHER", "REM"] {
        assert!(
            !commits_show(&mut app, hidden),
            "不在所选分支里的独有提交 {hidden} 应消失"
        );
    }
    let merge_refs = commit_refs(&mut app, "MERGE");
    assert!(
        merge_refs.iter().any(|r| r == "HEAD -> main") && merge_refs.iter().any(|r| r == "o/main"),
        "main 与远端 o/main 的徽标都应保留：{merge_refs:?}"
    );
    assert!(
        !commit_refs(&mut app, "MAIN1")
            .iter()
            .any(|r| r == "release"),
        "未选中的 release 徽标不应显示"
    );

    // 7. 关闭 Show Remote Branches 后再右键 MERGE（其所在行对应主线与
    //    合入的 side 线）：主线在图中只剩 main（远端 o/main 未显示），菜单
    //    列出 (side, main)，不自动打开 Show Remote Branches，也不出现
    //    o/main 徽标。
    app.commit_graph_options.show_remote_branches = false;
    app.commit_graph_options.unselected.clear();
    app.sync_commit_graph_header();
    app.refresh_commit_graph();
    settle_only_branch_graph(&mut app, "关闭远端显示并恢复全量图");
    assert!(app.commit_graph.select_hash_centered(&merge_hash));
    draw(&mut app, 110, 44);
    assert!(
        !commits_show(&mut app, "REM"),
        "关闭远端显示后 o/remote 独有 REM 不应显示"
    );
    assert!(
        !commit_refs(&mut app, "MERGE").iter().any(|r| r == "o/main"),
        "关闭远端显示后 o/main 徽标不应显示"
    );

    right_click_commit(&mut app, "MERGE");
    pick_show_only_branch_menu(&mut app, &["main", "side"]);
    settle_only_branch_graph(&mut app, "关闭远端显示时过滤 MERGE 相关分支线");
    assert!(
        !app.commit_graph_options.show_remote_branches,
        "Show Remote Branches 未选中时不应被自动打开"
    );
    let expected: BTreeSet<String> = app
        .commit_graph_branches
        .iter()
        .filter(|b| !matches!(b.name.as_str(), "main" | "side"))
        .map(|b| b.name.clone())
        .collect();
    assert_eq!(app.commit_graph_options.unselected, expected);
    assert!(app.commit_graph_options.unselected.contains("o/main"));
    assert!(app.commit_graph_options.unselected.contains("o/remote"));
    assert!(app.commit_graph_options.unselected.contains("release"));
    assert!(app.commit_graph_options.unselected.contains("other"));
    assert_eq!(
        showing_only_branch_names(&app.status),
        Some(BTreeSet::from([
            "main".to_string(),
            "side".to_string(),
        ])),
        "状态栏只应列出本地相关分支 side/main"
    );
    assert!(!commits_show(&mut app, "OTHER"));
    assert!(!commits_show(&mut app, "REM"));
    for shown in ["MERGE", "MAIN1", "SIDE", "STIP", "BASE"] {
        assert!(
            commits_show(&mut app, shown),
            "关闭远端显示并过滤后应显示 {shown}"
        );
    }
    assert!(
        !commit_refs(&mut app, "MERGE").iter().any(|r| r == "o/main"),
        "关闭远端显示后过滤结果也不应出现 o/main 徽标"
    );
}

/// 过滤只显示 main 时，图上仍画着合入的 side 侧线；side 分支 tip 提交就在
/// 图中且是 merge 的非第一父直接父提交（只被过滤隐藏了行上的 refs，merge
/// 标题也没有分支名）。此时 “Show Only This Commit's Branch” 仍应按当前
/// 图侧线识别 side，点击后切换到 side 分支。
#[test]
fn commit_graph_menu_show_only_branch_uses_hidden_merge_line_tip() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit = |message: &str, file: &str| {
        std::fs::write(p.join(file), format!("{message}\n")).unwrap();
        assert!(git_succeeds(p, &["add", "."]));
        assert!(git_succeeds(p, &["commit", "-qm", message]));
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let base = commit("BASE", "base.txt");
    assert!(git_succeeds(p, &["checkout", "-qb", "side", &base]));
    let side = commit("SIDE", "side.txt");
    assert!(git_succeeds(p, &["checkout", "-q", "main"]));
    commit("MAIN1", "main.txt");
    assert!(git_succeeds(
        p,
        &["merge", "-q", "--no-ff", "-m", "MERGE", "side"]
    ));

    let opts = crate::git::CommitGraphOptions::default();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 100, &opts);
    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.commit_graph_options = opts;
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();

    // 模拟分支过滤弹层只勾选 main：side 行上的 refs 被隐藏，但它的 tip
    // 提交 SIDE 仍作为 MERGE 的合入侧线顶端画在当前图中。
    app.commit_graph_options.unselected = app
        .commit_graph_branches
        .iter()
        .filter(|branch| branch.name != "main")
        .map(|branch| branch.name.clone())
        .collect();
    app.sync_commit_graph_header();
    app.refresh_commit_graph();
    settle_only_branch_graph(&mut app, "过滤只显示 main 并显示合入侧线");
    draw(&mut app, 110, 44);
    assert!(commits_show(&mut app, "MERGE"));
    assert!(commits_show(&mut app, "SIDE"));
    assert!(commits_show(&mut app, "BASE"));
    assert!(
        !commit_refs(&mut app, "SIDE").iter().any(|r| r == "side"),
        "side 分支被过滤后行上不应有 side 徽标：{:?}",
        commit_refs(&mut app, "SIDE")
    );

    right_click_commit(&mut app, "SIDE");
    pick_show_only_branch_menu(&mut app, &["side"]);
    settle_only_branch_graph(&mut app, "点击隐藏合入侧线上的 SIDE 切到 side");
    assert_eq!(app.status, "Showing only branch side");
    assert!(commits_show(&mut app, "SIDE"));
    assert!(commits_show(&mut app, "BASE"));
    assert!(
        !commits_show(&mut app, "MAIN1") && !commits_show(&mut app, "MERGE"),
        "切到 side 分支后主线提交应消失：\n{:?}",
        app.commit_graph
            .selected_commit()
            .map(|c| c.summary.clone())
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(side.as_str()),
        "点击 SIDE 后应保持选中该侧线分支 tip"
    );
}

/// 已处于过滤状态且合入分支 tip 已前进到图外（这里 side 的 tip 是 STIP，
/// 只显示 main 时不在图里）：右键画在图上的合入侧线 SIDE 时，从 merge
/// 标题解析出 side，点击后切换到只显示 side 分支。
#[test]
fn commit_graph_menu_show_only_branch_uses_merge_title_for_advanced_side() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit = |message: &str, file: &str| {
        std::fs::write(p.join(file), format!("{message}\n")).unwrap();
        assert!(git_succeeds(p, &["add", "."]));
        assert!(git_succeeds(p, &["commit", "-qm", message]));
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let base = commit("BASE", "base.txt");
    assert!(git_succeeds(p, &["checkout", "-qb", "side", &base]));
    commit("SIDE", "side.txt");
    assert!(git_succeeds(p, &["checkout", "-q", "main"]));
    commit("MAIN1", "main.txt");
    assert!(git_succeeds(
        p,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge branch 'side' into 'main'",
            "side"
        ]
    ));
    assert!(git_succeeds(p, &["checkout", "-q", "side"]));
    commit("STIP", "side_tip.txt");
    assert!(git_succeeds(p, &["checkout", "-q", "main"]));

    let opts = crate::git::CommitGraphOptions::default();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 100, &opts);
    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.commit_graph_options = opts;
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();
    app.commit_graph_options.unselected = app
        .commit_graph_branches
        .iter()
        .filter(|branch| branch.name != "main")
        .map(|branch| branch.name.clone())
        .collect();
    app.sync_commit_graph_header();
    app.refresh_commit_graph();
    settle_only_branch_graph(&mut app, "过滤只显示 main");
    draw(&mut app, 110, 44);
    assert!(commits_show(&mut app, "SIDE"));
    assert!(!commits_show(&mut app, "STIP"), "side tip STIP 应在图外");

    // 过滤状态下右键 MERGE 本身：主线 main 加上 merge 标题补出的被隐藏
    // 合入侧 side，仍显示两个分支。
    right_click_commit(&mut app, "Merge branch 'side' into 'main'");
    let merge_label = show_only_branch_label(&app, &["side", "main"]);
    let labels = menu_labels(&app.context_menu.as_ref().expect("MERGE 菜单").items);
    assert!(
        labels.iter().any(|label| *label == merge_label),
        "过滤后右键 MERGE 应列出 (side, main)：{labels:?}"
    );
    app.context_menu = None;

    right_click_commit(&mut app, "SIDE");
    pick_show_only_branch_menu(&mut app, &["side"]);
    settle_only_branch_graph(&mut app, "过滤状态下点击侧线 SIDE 切到 side 分支");
    assert_eq!(app.status, "Showing only branch side");
    for shown in ["STIP", "SIDE", "BASE"] {
        assert!(
            commits_show(&mut app, shown),
            "切到 side 分支后应显示 {shown}"
        );
    }
    for hidden in ["MERGE", "MAIN1"] {
        assert!(
            !commits_show(&mut app, hidden),
            "切到 side 分支后 {hidden} 应消失"
        );
    }
}

/// 在 lane diff 留下的 `graph_revspec` 范围视图里执行“只显示当前 commit 所在
/// 分支”：动作应清除范围视图，再按当前图该提交所在分支线过滤显示完整分支历史。
#[test]
fn commit_graph_menu_show_only_branch_clears_lane_range_revspec() {
    let (tmp, _tag1) = only_branch_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    let opts = crate::git::CommitGraphOptions::default();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 100, &opts);
    app.commit_graph_options = opts;
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();

    // 模拟 Agent: Diff Lane Against Its Base 的 `base..branch` 范围视图：
    // 只包含 side 分支独有的 STIP 提交。
    app.graph_revspec = Some("side~1..side".to_string());
    app.refresh_commit_graph();
    settle_only_branch_graph(&mut app, "加载 lane diff 范围视图");
    draw(&mut app, 110, 44);
    assert!(commits_show(&mut app, "STIP"), "范围视图应显示 STIP");
    assert!(
        !commits_show(&mut app, "MAIN1"),
        "范围视图 main..side 不应显示范围外的 MAIN1"
    );

    right_click_commit(&mut app, "STIP");
    pick_show_only_branch_menu(&mut app, &["side"]);
    settle_only_branch_graph(&mut app, "范围视图下过滤 side 分支");

    assert_eq!(app.graph_revspec, None, "动作应清除 graph_revspec 范围视图");
    assert!(app.commit_graph.filter_active());
    assert_eq!(app.commit_graph.filter_names(), ["side"]);
    assert_eq!(app.status, "Showing only branch side");
    for shown in ["STIP", "SIDE", "BASE"] {
        assert!(
            commits_show(&mut app, shown),
            "退出范围视图并过滤 side 后应显示 {shown}"
        );
    }
    for hidden in ["MAIN1", "MERGE", "OTHER", "REM"] {
        assert!(
            !commits_show(&mut app, hidden),
            "过滤 side 后不应显示其他分支提交 {hidden}"
        );
    }
}

/// Show Only This Commit's Branch 刷新落地后保证当前选中提交继续选中并居中：
/// 过滤改变行顺序/重置滚动时把选中行滚到可见区中央；动作前选中的提交仍在
/// 过滤后的图中时优先保留它（即使右键目标不同）；动作前选中的提交被过滤掉
/// 时退回菜单目标提交；刷新期间用户改选其它提交或 working tree 时不覆盖；
/// 目标还没加载且窗口未到尽头时翻倍扩图直到找到或到达上限。
#[test]
fn commit_graph_show_only_branch_keeps_selected_commit_centered() {
    use std::collections::BTreeSet;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit = |message: &str| {
        std::fs::write(p.join("f.txt"), format!("{message}\n")).unwrap();
        git_ok(p, &["add", "f.txt"]);
        git_ok(p, &["commit", "-q", "-m", message]);
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let root = commit("C00");
    let mut hashes = vec![root];
    for idx in 1..30 {
        hashes.push(commit(&format!("C{idx:02}")));
    }
    git_ok(p, &["checkout", "-q", "-b", "feature"]);
    commit("F_ONLY");
    git_ok(p, &["checkout", "-q", "main"]);
    git_ok(p, &["checkout", "-q", "-b", "side", &hashes[0]]);
    let side_only = commit("S_ONLY");
    git_ok(p, &["checkout", "-q", "main"]);
    let c10 = hashes[10].clone();
    let c11 = hashes[11].clone();

    let opts = crate::git::CommitGraphOptions::default();
    let mut app = commit_graph_app(p);
    let restore_full_graph = |app: &mut App| {
        app.commit_graph_options.unselected.clear();
        app.sync_commit_graph_header();
        app.refresh_commit_graph();
        settle_only_branch_graph(app, "恢复全量图");
        draw(app, 110, 44);
    };
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    app.commit_graph_options = opts.clone();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 100, &opts);
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();
    app.graph_limit = crate::app::scm::COMMIT_GRAPH_LIMIT;
    draw(&mut app, 110, 44);

    // 1. 选中 C10 后对它执行 Show Only：过滤隐藏 side 分支，C10 继续选中且居中。
    assert!(app.commit_graph.select_hash_centered(&c10));
    draw(&mut app, 110, 44);
    right_click_commit(&mut app, "C10");
    pick_show_only_branch_menu(&mut app, &["feature", "main"]);
    settle_only_branch_graph(&mut app, "过滤包含 C10 的 feature/main");
    assert!(app.graph_center_pending.is_none());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c10.as_str()),
        "过滤后 C10 应继续被选中"
    );
    draw(&mut app, 110, 44);
    let row = app.commit_graph.selected_row().expect("应选中 C10");
    let view = app.commit_graph.viewport_commit_rows();
    assert!(view >= 4, "COMMITS 可见区容量应足够居中：{view}");
    assert!(row >= view / 2, "C10 上方应有足够行验证居中：row={row}");
    assert_eq!(
        app.commit_graph.scroll_offset(),
        row - view / 2,
        "过滤后选中的 C10 应居中显示"
    );
    assert!(!commits_show(&mut app, "S_ONLY"), "side 分支独有提交应被过滤");
    assert_eq!(
        showing_only_branch_names(&app.status),
        Some(BTreeSet::from([
            "feature".to_string(),
            "main".to_string(),
        ]))
    );

    // 2. 动作前选中的 C11 仍在过滤图中：即使右键 C10，也保持当前选中的 C11
    //    并居中，不跳去菜单目标。
    restore_full_graph(&mut app);
    assert!(app.commit_graph.select_hash_centered(&c11));
    draw(&mut app, 110, 44);
    right_click_commit(&mut app, "C10");
    pick_show_only_branch_menu(&mut app, &["feature", "main"]);
    settle_only_branch_graph(&mut app, "保留当前选中的 C11");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c11.as_str()),
        "当前选中的 C11 应保持选中"
    );
    draw(&mut app, 110, 44);
    let row = app.commit_graph.selected_row().expect("应选中 C11");
    let view = app.commit_graph.viewport_commit_rows();
    assert_eq!(app.commit_graph.scroll_offset(), row - view / 2);

    // 3. 动作前选中的是 side 分支独有提交：过滤后该提交消失，退回菜单目标
    //    C10 并居中（选中 S_ONLY 后视图滚动到侧分支，直接派发菜单动作）。
    restore_full_graph(&mut app);
    assert!(app.commit_graph.select_hash_centered(&side_only));
    draw(&mut app, 110, 44);
    let c10_short = git_stdout(p, &["rev-parse", "--short", &c10]);
    app.dispatch_menu_action(
        MenuAction::CommitAction {
            action: crate::app::scm::CommitAction::ShowOnlyBranch,
            hash: c10.clone(),
            short: c10_short,
        },
        app.tree.root.clone(),
    );
    settle_only_branch_graph(&mut app, "选中提交被过滤后退回菜单目标 C10");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c10.as_str()),
        "动作前选中被过滤掉时应退回菜单目标 C10"
    );
    draw(&mut app, 110, 44);
    let row = app.commit_graph.selected_row().expect("应选中 C10");
    let view = app.commit_graph.viewport_commit_rows();
    assert_eq!(app.commit_graph.scroll_offset(), row - view / 2);

    // 3b. 动作前没有选中具体提交（停在上面的 working tree）：直接派发 Show
    //     Only 目标 C10 时立即定位到菜单目标，过滤刷新后仍选中并居中。
    restore_full_graph(&mut app);
    app.commit_graph.select_working_tree();
    let c10_short = git_stdout(p, &["rev-parse", "--short", &c10]);
    app.dispatch_menu_action(
        MenuAction::CommitAction {
            action: crate::app::scm::CommitAction::ShowOnlyBranch,
            hash: c10.clone(),
            short: c10_short,
        },
        app.tree.root.clone(),
    );
    assert_eq!(
        app.graph_center_pending,
        Some((c10.clone(), Some(c10.clone()))),
        "动作前未选中提交时应立即选中菜单目标并挂起居中"
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c10.as_str()),
        "Show Only 应立即选中菜单目标提交"
    );
    settle_only_branch_graph(&mut app, "working tree 上 Show Only 目标 C10");
    assert!(app.graph_center_pending.is_none());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c10.as_str())
    );
    draw(&mut app, 110, 44);
    let row = app.commit_graph.selected_row().expect("应选中 C10");
    let view = app.commit_graph.viewport_commit_rows();
    assert_eq!(app.commit_graph.scroll_offset(), row - view / 2);

    // 4. 刷新期间用户改选到菜单回退目标时仍继续处理（不算改选冲突）；
    //    改选其它提交或 working tree 时则丢弃恢复、不覆盖用户的新选择。
    app.graph_center_pending = Some((side_only.clone(), Some(c10.clone())));
    assert!(app.commit_graph.select_hash_centered(&c10));
    app.continue_pending_graph_center();
    assert!(app.graph_center_pending.is_none());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c10.as_str())
    );
    app.graph_center_pending = Some((c10.clone(), Some(c10.clone())));
    let other_pick = hashes[3].clone();
    assert!(app.commit_graph.select_hash_centered(&other_pick));
    app.continue_pending_graph_center();
    assert!(app.graph_center_pending.is_none(), "用户改选其它提交应丢弃居中恢复");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(other_pick.as_str())
    );
    app.graph_center_pending = Some((c10.clone(), Some(c10.clone())));
    app.commit_graph.select_working_tree();
    app.continue_pending_graph_center();
    assert!(app.graph_center_pending.is_none(), "用户改选 working tree 应丢弃居中恢复");
    assert!(app.commit_graph.selected_working_tree());
    app.graph_center_pending = Some((c10.clone(), None));
    app.commit_graph.select_working_tree();
    app.continue_pending_graph_center();
    assert!(
        app.graph_center_pending.is_none(),
        "通用过滤刷新期间改选 working tree 也应丢弃居中恢复"
    );
    assert!(app.commit_graph.selected_working_tree());

    // 5. 目标提交尚未加载且窗口未到尽头：翻倍扩图后再选中并居中。
    let (commits2, branches2) = crate::git::commit_graph_with_options(p, 2, &opts);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.graph_limit = 2;
    app.commit_graph_branches = branches2;
    // 先让当前选中落在一个不在这 2 行里的提交，再装入 2 行图，模拟刷新
    // 落地后 set_rows 把原选中清空（而非用户改选 working tree）。
    assert!(app.commit_graph.select_hash_centered(&c11));
    app.commit_graph.set_rows(crate::git::layout_graph(commits2));
    assert!(!app.commit_graph.has_selection());
    app.graph_center_pending = Some((c10.clone(), None));
    app.continue_pending_graph_center();
    assert_eq!(app.graph_limit, 4, "目标未加载时应先翻倍扩图");
    assert!(app.graph_center_pending.is_some());
    assert!(app.graph_fetch.is_some());
    settle_only_branch_graph(&mut app, "居中恢复翻倍扩图直到加载 C10");
    assert!(app.graph_center_pending.is_none());
    assert!(
        app.graph_limit > 2,
        "找到目标前的扩图应保留扩大后的窗口：{}",
        app.graph_limit
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c10.as_str()),
        "扩图加载到 C10 后应选中它"
    );
    draw(&mut app, 110, 44);
    let row = app.commit_graph.selected_row().expect("应选中 C10");
    let view = app.commit_graph.viewport_commit_rows();
    assert_eq!(app.commit_graph.scroll_offset(), row - view / 2);

    // 5b. Show Only 带菜单回退目标、原选中提交已不可恢复且回退目标未加载：
    //     同样翻倍扩图，加载到回退目标后选中并居中。
    let (commits2b, branches2b) = crate::git::commit_graph_with_options(p, 2, &opts);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.graph_limit = 2;
    app.commit_graph_branches = branches2b;
    assert!(app.commit_graph.select_hash_centered(&c11));
    app.commit_graph.set_rows(crate::git::layout_graph(commits2b));
    assert!(!app.commit_graph.has_selection());
    app.graph_center_pending = Some((
        "0000000000000000000000000000000000000000".to_string(),
        Some(c10.clone()),
    ));
    app.continue_pending_graph_center();
    assert_eq!(app.graph_limit, 4, "回退目标未加载时也应先翻倍扩图");
    assert!(app.graph_center_pending.is_some());
    settle_only_branch_graph(&mut app, "回退目标翻倍扩图直到加载 C10");
    assert!(app.graph_center_pending.is_none());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c10.as_str()),
        "扩图加载到回退目标后应选中菜单目标 C10"
    );
    draw(&mut app, 110, 44);
    let row = app.commit_graph.selected_row().expect("应选中 C10");
    let view = app.commit_graph.viewport_commit_rows();
    assert_eq!(app.commit_graph.scroll_offset(), row - view / 2);

    // 6. 到达扩图上限仍找不到目标：清掉挂起，不再刷新；空图回开头选中
    //    working tree。
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.graph_limit = crate::app::scm::COMMIT_GRAPH_LIMIT_MAX;
    assert!(app.commit_graph.select_hash_centered(&c11));
    app.commit_graph.set_rows(Vec::new());
    assert!(!app.commit_graph.has_selection());
    app.graph_center_pending = Some(("missing".to_string(), None));
    app.continue_pending_graph_center();
    assert!(app.graph_center_pending.is_none());
    assert!(app.graph_fetch.is_none() && !app.graph_refetch_queued);
    assert!(app.commit_graph.selected_working_tree());

    // 6b. Show Only 回退目标到达上限仍找不到：同样清掉挂起、不刷新，并回到
    //     图开头（空图选中 working tree）。
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.graph_limit = crate::app::scm::COMMIT_GRAPH_LIMIT_MAX;
    app.commit_graph.set_rows(Vec::new());
    app.commit_graph.select(0);
    assert!(!app.commit_graph.has_selection());
    app.graph_center_pending = Some((
        "missing-preferred".to_string(),
        Some("missing-target".to_string()),
    ));
    app.continue_pending_graph_center();
    assert!(app.graph_center_pending.is_none());
    assert!(app.graph_fetch.is_none() && !app.graph_refetch_queued);
    assert!(app.commit_graph.selected_working_tree());
}

/// 已设置分支过滤后再修改过滤条件（Filter Branches 弹层的 Space 切换、
/// Show All、Ctrl+R 远端开关与 COMMITS Settings 选项切换）：动作前选中的
/// 提交继续选中并在刷新落地后居中；改选的分支不再包含它时，选中回到图
/// 开头第一条提交；动作前选中 working tree 时修改过滤条件保持 working tree。
#[test]
fn commit_graph_filter_edit_keeps_selected_commit_centered_and_resets_start() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit = |message: &str| {
        std::fs::write(p.join("f.txt"), format!("{message}\n")).unwrap();
        git_ok(p, &["add", "f.txt"]);
        git_ok(p, &["commit", "-q", "-m", message]);
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let root = commit("C00");
    let mut hashes = vec![root];
    for idx in 1..30 {
        hashes.push(commit(&format!("C{idx:02}")));
    }
    git_ok(p, &["checkout", "-q", "-b", "feature"]);
    commit("F_ONLY");
    git_ok(p, &["checkout", "-q", "main"]);
    git_ok(p, &["checkout", "-q", "-b", "side", &hashes[0]]);
    commit("S_ONLY");
    git_ok(p, &["checkout", "-q", "main"]);
    let c10 = hashes[10].clone();

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    app.sidebar_view = SidebarView::SourceControl;
    app.show_tree = true;
    let branches = crate::git::commit_graph_branches(p);
    // 初始处于“只显示 main”的分支过滤状态。
    app.commit_graph_options = crate::git::CommitGraphOptions::default();
    app.commit_graph_options.unselected = branches
        .iter()
        .filter(|b| b.name != "main")
        .map(|b| b.name.clone())
        .collect();
    let (commits, branches) =
        crate::git::commit_graph_with_options(p, 100, &app.commit_graph_options);
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();
    app.graph_limit = crate::app::scm::COMMIT_GRAPH_LIMIT;
    draw(&mut app, 110, 44);

    // 过滤后选中 C10 并居中。
    assert!(app.commit_graph.select_hash_centered(&c10));
    draw(&mut app, 110, 44);
    let row = app.commit_graph.selected_row().expect("应选中 C10");
    let view = app.commit_graph.viewport_commit_rows();
    assert!(view >= 4, "COMMITS 可见区容量应足够居中：{view}");
    assert_eq!(app.commit_graph.scroll_offset(), row - view / 2);
    let assert_c10_centered = |app: &mut App| {
        assert_eq!(
            app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
            Some(c10.as_str())
        );
        draw(app, 110, 44);
        let row = app.commit_graph.selected_row().expect("应选中 C10");
        let view = app.commit_graph.viewport_commit_rows();
        assert_eq!(app.commit_graph.scroll_offset(), row - view / 2);
    };

    // 1. 打开 Filter Branches 弹层，输入 feature 并 Space 加选 feature：
    //    过滤后的新图顶部多出 feature 独有提交，C10 行位置变化，但继续选中
    //    并在刷新落地后居中。
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(app.commit_filter.is_some());
    for ch in "feature".chars() {
        press(&mut app, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(
        app.graph_center_pending.is_some(),
        "修改分支过滤条件应挂起当前选中提交的居中恢复"
    );
    settle_only_branch_graph(&mut app, "过滤弹层加选 feature");
    assert!(app.graph_center_pending.is_none());
    let names = app.commit_graph.filter_names().to_vec();
    assert!(names.contains(&"main".to_string()), "names={names:?}");
    assert!(names.contains(&"feature".to_string()), "names={names:?}");
    assert_c10_centered(&mut app);

    // 2. 弹层里清空查询并搜 side，把高亮移到 Show All 行按 Space 恢复全选：
    //    C10 继续选中并居中。
    for _ in 0.."feature".len() {
        press(&mut app, KeyCode::Backspace, KeyModifiers::NONE);
    }
    for ch in "side".chars() {
        press(&mut app, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 0);
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(
        app.commit_graph_options.unselected.is_empty(),
        "Show All 应清空过滤"
    );
    assert!(app.graph_center_pending.is_some());
    settle_only_branch_graph(&mut app, "过滤弹层切回 Show All");
    assert!(app.graph_center_pending.is_none());
    assert_c10_centered(&mut app);

    // 3. Show All 模式下选择 side（其历史不含 C10）：只保留 side，刷新落地
    //    后 C10 消失，选中跳到图开头第一条提交 S_ONLY。
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert_eq!(
        app.commit_graph_options
            .selected_branches(&app.commit_graph_branches)
            .iter()
            .map(|b| b.name.as_str())
            .collect::<Vec<_>>(),
        vec!["side"]
    );
    assert!(app.graph_center_pending.is_some());
    settle_only_branch_graph(&mut app, "只选 side 排除 C10");
    assert!(app.graph_center_pending.is_none());
    assert!(!app.commit_graph.contains_commit(&c10));
    assert_eq!(
        app.commit_graph.selected_row(),
        Some(0),
        "原选中提交不再属于所选分支时应回到图开头"
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.summary.as_str()),
        Some("S_ONLY")
    );
    assert_eq!(app.commit_graph.scroll_offset(), 0);

    // 4. 弹层里 Ctrl+R 切换 Show Remote Branches：同样记录当前选中的
    //    S_ONLY，刷新落地后继续保持选中。
    assert!(app.commit_filter.is_some());
    let remote_before = app.commit_graph_options.show_remote_branches;
    press(&mut app, KeyCode::Char('r'), KeyModifiers::CONTROL);
    assert_ne!(app.commit_graph_options.show_remote_branches, remote_before);
    assert!(app.graph_center_pending.is_some(), "Ctrl+R 应挂起居中恢复");
    settle_only_branch_graph(&mut app, "过滤弹层 Ctrl+R 切换远端显示");
    assert!(app.graph_center_pending.is_none());
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.summary.as_str()),
        Some("S_ONLY"),
        "切换远端显示后选中的 S_ONLY 应保持选中"
    );
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_filter.is_none());

    // 5. 恢复 Show All 并重新选中 C10 居中，再按 S 打开 Settings 切换显示
    //    选项：同样保持 C10 选中并居中。
    app.commit_graph_options.unselected.clear();
    app.sync_commit_graph_header();
    app.refresh_commit_graph();
    settle_only_branch_graph(&mut app, "恢复全量图");
    draw(&mut app, 110, 44);
    assert!(app.commit_graph.select_hash_centered(&c10));
    draw(&mut app, 110, 44);
    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    assert!(app.commit_settings.is_some());
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(!app.commit_graph_options.show_stashes);
    assert!(
        app.graph_center_pending.is_some(),
        "切换 Settings 选项应挂起居中恢复"
    );
    settle_only_branch_graph(&mut app, "Settings 切换 Show Stashes");
    assert!(app.graph_center_pending.is_none());
    assert_c10_centered(&mut app);
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_settings.is_none());

    // 6. 动作前选中 working tree 时修改过滤条件不挂起提交居中恢复，刷新
    //    落地后保持 working tree。
    app.commit_graph.select_working_tree();
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(app.commit_filter.is_some());
    for ch in "side".chars() {
        press(&mut app, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(
        app.graph_center_pending.is_none(),
        "选中 working tree 时修改过滤条件不应挂起提交居中恢复"
    );
    settle_only_branch_graph(&mut app, "working tree 上修改过滤条件");
    assert!(app.commit_graph.selected_working_tree());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_filter.is_none());
}

/// 通用分支过滤刷新落地后的居中恢复：原选中提交仍在所选分支历史中但落在
/// 加载窗口之外时翻倍扩图找回；原提交已不在所选分支历史中（即使窗口饱和）
/// 时不扩图直接回到图开头；完整历史（未饱和）也回到开头；空图回开头选中
/// working tree。
#[test]
fn commit_graph_filter_center_widens_window_only_when_commit_in_branches() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit = |message: &str| {
        std::fs::write(p.join("f.txt"), format!("{message}\n")).unwrap();
        git_ok(p, &["add", "f.txt"]);
        git_ok(p, &["commit", "-q", "-m", message]);
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let root = commit("C00");
    let mut hashes = vec![root];
    for idx in 1..30 {
        hashes.push(commit(&format!("C{idx:02}")));
    }
    git_ok(p, &["checkout", "-q", "-b", "feature"]);
    commit("F_ONLY");
    git_ok(p, &["checkout", "-q", "main"]);
    git_ok(p, &["checkout", "-q", "-b", "side", &hashes[0]]);
    for idx in 1..=5 {
        commit(&format!("S{idx:02}"));
    }
    git_ok(p, &["checkout", "-q", "main"]);
    let c10 = hashes[10].clone();

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    app.sidebar_view = SidebarView::SourceControl;
    app.show_tree = true;

    let branches = crate::git::commit_graph_branches(p);
    let mut main_opts = crate::git::CommitGraphOptions::default();
    main_opts.unselected = branches
        .iter()
        .filter(|b| b.name != "main")
        .map(|b| b.name.clone())
        .collect();
    let mut side_opts = crate::git::CommitGraphOptions::default();
    side_opts.unselected = branches
        .iter()
        .filter(|b| b.name != "side")
        .map(|b| b.name.clone())
        .collect();
    let (main_full, branches) = crate::git::commit_graph_with_options(p, 100, &main_opts);
    let (main_3, _) = crate::git::commit_graph_with_options(p, 3, &main_opts);
    let (side_full, _) = crate::git::commit_graph_with_options(p, 100, &side_opts);
    let (side_3, _) = crate::git::commit_graph_with_options(p, 3, &side_opts);
    assert!(main_full.iter().any(|c| c.hash == c10));
    assert_eq!(side_full.len(), 6, "side 分支历史应含 S01..S05 与 C00");
    assert_eq!(main_3.len(), 3);
    assert_eq!(side_3.len(), 3);

    // 1. 只选 main、窗口 3 行，模拟过滤前选中 C10 但窗口装不下它：落地后
    //    set_rows 清空选中，挂起恢复判断 C10 仍属于 main 历史并翻倍扩图，
    //    直到加载 C10 后选中并居中。
    app.commit_graph_options = main_opts.clone();
    app.commit_graph_branches = branches.clone();
    app.sync_commit_graph_header();
    app.commit_graph.set_rows(crate::git::layout_graph(main_full));
    draw(&mut app, 110, 44);
    assert!(app.commit_graph.select_hash_centered(&c10));
    draw(&mut app, 110, 44);
    app.graph_limit = 3;
    app.commit_graph.set_rows(crate::git::layout_graph(main_3));
    assert!(!app.commit_graph.has_selection());
    app.graph_center_pending = Some((c10.clone(), None));
    app.continue_pending_graph_center();
    assert_eq!(
        app.graph_limit, 6,
        "窗口饱和且提交仍属于所选分支时应翻倍扩图"
    );
    assert!(app.graph_center_pending.is_some());
    settle_only_branch_graph(&mut app, "居中恢复翻倍扩图直到加载 C10");
    assert!(app.graph_center_pending.is_none());
    assert!(
        app.graph_limit >= 24,
        "应扩图到能容纳 C10：{}",
        app.graph_limit
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c10.as_str())
    );
    draw(&mut app, 110, 44);
    let row = app.commit_graph.selected_row().expect("应选中 C10");
    let view = app.commit_graph.viewport_commit_rows();
    assert_eq!(app.commit_graph.scroll_offset(), row - view / 2);

    // 2. 只选 side、窗口饱和（3 行）但 C10 已不在所选分支历史中：不得继续
    //    扩图，直接回到图开头第一条提交 S05。
    assert!(app.commit_graph.select_hash_centered(&c10));
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.graph_limit = 3;
    app.commit_graph_options = side_opts.clone();
    app.sync_commit_graph_header();
    app.commit_graph.set_rows(crate::git::layout_graph(side_3));
    assert!(!app.commit_graph.has_selection());
    app.graph_center_pending = Some((c10.clone(), None));
    app.continue_pending_graph_center();
    assert!(app.graph_center_pending.is_none());
    assert!(
        app.graph_fetch.is_none() && !app.graph_refetch_queued,
        "提交不在所选分支历史中时不应扩图刷新"
    );
    assert_eq!(app.graph_limit, 3, "不应扩大加载窗口");
    assert_eq!(app.commit_graph.selected_row(), Some(0));
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.summary.as_str()),
        Some("S05")
    );
    assert_eq!(app.commit_graph.scroll_offset(), 0);

    // 3. 完整 history（6 行 < limit 100，未饱和）：同样回到开头且不刷新。
    app.commit_graph_options = main_opts.clone();
    app.sync_commit_graph_header();
    let (main_full_again, _) = crate::git::commit_graph_with_options(p, 100, &main_opts);
    app.commit_graph.set_rows(crate::git::layout_graph(main_full_again));
    assert!(app.commit_graph.select_hash_centered(&c10));
    app.graph_center_pending = Some((c10.clone(), None));
    app.commit_graph_options = side_opts.clone();
    app.sync_commit_graph_header();
    app.graph_limit = 100;
    app.commit_graph.set_rows(crate::git::layout_graph(side_full));
    assert!(!app.commit_graph.has_selection());
    app.continue_pending_graph_center();
    assert!(app.graph_center_pending.is_none());
    assert!(app.graph_fetch.is_none() && !app.graph_refetch_queued);
    assert_eq!(app.graph_limit, 100);
    assert_eq!(app.commit_graph.selected_row(), Some(0));
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.summary.as_str()),
        Some("S05")
    );

    // 4. 空图：回到开头时选中 working tree。
    app.commit_graph.set_rows(Vec::new());
    assert!(!app.commit_graph.has_selection());
    app.graph_center_pending = Some((c10.clone(), None));
    app.continue_pending_graph_center();
    assert!(app.graph_center_pending.is_none());
    assert!(app.commit_graph.selected_working_tree());
    assert!(app.graph_fetch.is_none() && !app.graph_refetch_queued);
}

/// 开启 “Only follow the first parent of commits” 后：所选分支窗口饱和时，
/// 仅经 merge 第二父可达的原选中提交应视为已被过滤，不扩图直接回到图开头；
/// 确实在所选分支第一父链上但未加载的提交仍扩图找回并居中，且跨多轮扩图
/// 只执行一次含分支判定（确认后缓存，完成/清理时清零）。
#[test]
fn commit_graph_filter_center_honors_first_parent_history() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit = |message: &str, file: &str| {
        std::fs::write(p.join(file), format!("{message}\n")).unwrap();
        git_ok(p, &["add", file]);
        git_ok(p, &["commit", "-q", "-m", message]);
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let a0 = commit("A00", "f.txt");
    let mut main_hashes = vec![a0];
    for idx in 1..=5 {
        main_hashes.push(commit(&format!("A{idx:02}"), "f.txt"));
    }
    git_ok(p, &["checkout", "-q", "-b", "side", &main_hashes[2]]);
    let side1 = commit("S01", "side.txt");
    commit("S02", "side.txt");
    git_ok(p, &["checkout", "-q", "main"]);
    git_ok(p, &["merge", "-q", "--no-ff", "-m", "MERGE", "side"]);
    for idx in 1..=10 {
        main_hashes.push(commit(&format!("B{idx:02}"), "main.txt"));
    }
    let b1 = main_hashes[6].clone();

    let branches = crate::git::commit_graph_branches(p);
    let mut first_parent_opts = crate::git::CommitGraphOptions::default();
    first_parent_opts.first_parent = true;
    first_parent_opts.unselected = branches
        .iter()
        .filter(|b| b.name != "main")
        .map(|b| b.name.clone())
        .collect();
    let mut normal_opts = first_parent_opts.clone();
    normal_opts.first_parent = false;
    let (first_parent_full, branches) =
        crate::git::commit_graph_with_options(p, 100, &first_parent_opts);
    assert!(
        first_parent_full.iter().all(|c| c.hash != side1),
        "first-parent 图不应包含仅经 merge 第二父可达的 S01"
    );
    assert!(first_parent_full.iter().any(|c| c.hash == b1));
    let (normal_full, _) = crate::git::commit_graph_with_options(p, 100, &normal_opts);
    assert!(
        normal_full.iter().any(|c| c.hash == side1),
        "关闭 first-parent 时 main 历史包含 merge 第二父的 S01"
    );

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    app.sidebar_view = SidebarView::SourceControl;
    app.show_tree = true;
    app.commit_graph_branches = branches;
    app.sync_commit_graph_header();

    // 1. 仅经 merge 第二父可达的 S01：first-parent 窗口饱和（3 行）时视为
    //    已被过滤，不扩图，直接回到图开头第一条提交 B10。
    app.commit_graph_options = normal_opts.clone();
    app.sync_commit_graph_header();
    app.commit_graph.set_rows(crate::git::layout_graph(normal_full));
    draw(&mut app, 110, 44);
    assert!(app.commit_graph.select_hash_centered(&side1));
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.graph_limit = 3;
    let (first_parent_3, _) =
        crate::git::commit_graph_with_options(p, 3, &first_parent_opts);
    app.commit_graph_options = first_parent_opts.clone();
    app.sync_commit_graph_header();
    app.commit_graph.set_rows(crate::git::layout_graph(first_parent_3));
    assert!(!app.commit_graph.has_selection());
    app.graph_center_pending = Some((side1.clone(), None));
    app.continue_pending_graph_center();
    assert!(app.graph_center_pending.is_none());
    assert!(
        !app.graph_center_widening,
        "first-parent 排除的提交不应设置扩图判定缓存"
    );
    assert!(
        app.graph_fetch.is_none() && !app.graph_refetch_queued,
        "提交不在 first-parent 历史中时不应扩图刷新"
    );
    assert_eq!(app.graph_limit, 3, "不应扩大加载窗口");
    assert_eq!(app.commit_graph.selected_row(), Some(0));
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.summary.as_str()),
        Some("B10")
    );
    assert_eq!(app.commit_graph.scroll_offset(), 0);

    // 2. B01 在 main 第一父链上但不在 3 行窗口内：first-parent 下仍应扩图
    //    找回（3 -> 6 -> 12）并居中，多轮扩图使用首次判定缓存。
    app.commit_graph_options = normal_opts.clone();
    app.sync_commit_graph_header();
    let (normal_full_again, _) =
        crate::git::commit_graph_with_options(p, 100, &normal_opts);
    app.commit_graph.set_rows(crate::git::layout_graph(normal_full_again));
    draw(&mut app, 110, 44);
    assert!(app.commit_graph.select_hash_centered(&b1));
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.graph_limit = 3;
    let (first_parent_3_again, _) =
        crate::git::commit_graph_with_options(p, 3, &first_parent_opts);
    app.commit_graph_options = first_parent_opts;
    app.sync_commit_graph_header();
    app.commit_graph.set_rows(crate::git::layout_graph(first_parent_3_again));
    assert!(!app.commit_graph.has_selection());
    app.graph_center_pending = Some((b1.clone(), None));
    app.continue_pending_graph_center();
    assert_eq!(
        app.graph_limit, 6,
        "仍在第一父链且窗口饱和时应翻倍扩图"
    );
    assert!(
        app.graph_center_widening,
        "确认仍在所选分支历史后应缓存判定结果"
    );
    assert!(app.graph_center_pending.is_some());
    settle_only_branch_graph(&mut app, "first-parent 扩图直到加载 B01");
    assert!(app.graph_center_pending.is_none());
    assert!(
        !app.graph_center_widening,
        "居中完成后应清掉扩图判定缓存"
    );
    assert_eq!(app.graph_limit, 12, "应扩图 3 -> 6 -> 12 到包含 B01");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(b1.as_str())
    );
    draw(&mut app, 110, 44);
    let row = app.commit_graph.selected_row().expect("应选中 B01");
    let view = app.commit_graph.viewport_commit_rows();
    assert_eq!(app.commit_graph.scroll_offset(), row - view / 2);
}

/// 在编辑器 COMMITS 标签页里点击提交（切换前在编辑器大视口可见、但超出
/// 侧栏图默认窗口），再点击该提交 CHANGES 里的文件打开 diff：COMMITS 标签
/// 页让位、图回到侧栏较小可见区后，刚选中的提交继续保持选中并居中，比较
/// 状态也不被破坏。
#[test]
fn commit_graph_changes_click_keeps_selected_commit_centered() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let mut shas = Vec::new();
    let mut shorts = Vec::new();
    for idx in 0..30 {
        std::fs::write(p.join("f.txt"), format!("C{idx:02}\n")).unwrap();
        git_ok(p, &["add", "f.txt"]);
        git_ok(p, &["commit", "-q", "-m", &format!("C{idx:02}")]);
        shas.push(git_stdout(p, &["rev-parse", "HEAD"]));
        shorts.push(git_stdout(p, &["rev-parse", "--short", "HEAD"]));
    }
    let c17 = shas[17].clone();
    let c17_short = shorts[17].clone();
    let c16 = shas[16].clone();

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.vim.enabled = false;
    app.open_commit_graph_in_editor();
    assert!(app.commit_graph_in_editor());
    draw(&mut app, 110, 60);
    assert!(app.source_control.commits_hidden, "编辑器显示时侧栏隐藏 COMMITS");

    // 在编辑器大视口里普通点击 C17（不居中，scroll 仍在顶部）；该行在
    // 编辑器视口可见，但超出切回侧栏后默认的较小图窗口。
    let row = (0..app.commit_graph.commit_count())
        .find(|&i| {
            app.commit_graph
                .commit_row(i)
                .is_some_and(|c| c.summary == "C17")
        })
        .expect("编辑器图应包含 C17");
    assert_eq!(app.commit_graph.scroll_offset(), 0);
    app.commit_graph.select(row);
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c17.as_str())
    );
    app.commit_graph.set_compare_pair(&c17, &c16);
    draw(&mut app, 110, 60);
    assert_eq!(
        app.commit_graph.scroll_offset(),
        0,
        "C17 在编辑器大视口中可见，普通点击不改变顶部滚动位置"
    );

    // 打开 C17 详情并点击 CHANGES 里的 f.txt：编辑器打开 diff 标签，COMMITS
    // 切回侧栏。
    app.open_commit_detail(&c17, &c17_short);
    finish_git_view(&mut app, "加载 C17 详情");
    assert!(app.source_control.detail.is_some(), "C17 详情已加载");
    app.open_source_control_entry(0);
    finish_git_view(&mut app, "打开 C17 的 f.txt diff");
    assert!(app.editor.diff.is_some(), "点击 CHANGES 文件应打开 diff");
    assert!(!app.commit_graph_in_editor(), "COMMITS 标签页让位给 diff");

    draw(&mut app, 110, 60);
    assert!(
        !app.editor.commit_graph_view,
        "COMMITS 已切回侧栏绘制"
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c17.as_str()),
        "点击 CHANGES 文件后 C17 应保持选中"
    );
    let row = app.commit_graph.selected_row().expect("C17 应保持选中");
    let view = app.commit_graph.viewport_commit_rows();
    assert!(view >= 3, "侧栏 COMMITS 可见区行数应足够：{view}");
    assert!(
        row >= view / 2,
        "C17 上方应有足够行验证居中：row={row} view={view}"
    );
    assert_eq!(
        app.commit_graph.scroll_offset(),
        row - view / 2,
        "切回侧栏较小可见区后 C17 应重新居中"
    );
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(c17.as_str()),
        "重新居中不应破坏比较基准"
    );
    assert_eq!(
        app.commit_graph.compare_peer().map(|c| c.hash.as_str()),
        Some(c16.as_str()),
        "重新居中不应破坏比较对象"
    );
}

/// 侧栏显示 COMMITS（不在编辑器标签页）时，点击详情 CHANGES 文件打开 diff
/// 不应让图让位，也不应调用 recenter_selected 改变滚动位置/模式。
#[test]
fn commit_graph_sidebar_changes_click_does_not_recenter() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let mut shas = Vec::new();
    let mut shorts = Vec::new();
    for idx in 0..30 {
        std::fs::write(p.join("f.txt"), format!("C{idx:02}\n")).unwrap();
        git_ok(p, &["add", "f.txt"]);
        git_ok(p, &["commit", "-q", "-m", &format!("C{idx:02}")]);
        shas.push(git_stdout(p, &["rev-parse", "HEAD"]));
        shorts.push(git_stdout(p, &["rev-parse", "--short", "HEAD"]));
    }
    let c10 = shas[10].clone();
    let c10_short = shorts[10].clone();

    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.vim.enabled = false;
    assert!(!app.commit_graph_in_editor(), "COMMITS 应在侧栏显示");
    draw(&mut app, 110, 60);

    let row = (0..app.commit_graph.commit_count())
        .find(|&i| {
            app.commit_graph
                .commit_row(i)
                .is_some_and(|c| c.summary == "C10")
        })
        .expect("图应包含 C10");
    app.commit_graph.select(row);
    app.open_commit_detail(&c10, &c10_short);
    finish_git_view(&mut app, "加载 C10 详情");
    assert!(app.source_control.detail.is_some(), "C10 详情已加载");
    draw(&mut app, 110, 60);
    // 手动把图滚到顶部（普通滚动模式）；C10 远在下方，若点击 CHANGES 文件
    // 无条件 recenter_selected，会把 scroll 推到 C10 居中并进入 Centered。
    app.commit_graph.scroll_up(100);
    draw(&mut app, 110, 60);
    let before = app.commit_graph.scroll_offset();
    assert_eq!(before, 0, "手动滚到顶部");

    app.open_source_control_entry(0);
    finish_git_view(&mut app, "打开 C10 的 f.txt diff");
    assert!(app.editor.diff.is_some(), "点击 CHANGES 文件应打开 diff");
    assert!(!app.commit_graph_in_editor(), "侧栏 COMMITS 不受影响");
    draw(&mut app, 110, 60);
    assert_eq!(
        app.commit_graph.scroll_offset(),
        before,
        "侧栏 COMMITS 点击 CHANGES 文件不应改变滚动位置"
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(c10.as_str()),
        "点击 CHANGES 文件后 C10 仍保持选中"
    );
}

/// 分支连线识别出的候选分支选一个：本地分支优先，其次已知远端分支；分支
/// 列表里都没有时回退第一个候选，空候选返回 None。
#[test]
fn pick_commit_graph_rail_branch_prefers_local_then_known_remote() {
    let tmp = tempfile::tempdir().unwrap();
    git_init_with_identity(tmp.path());
    let mut app = commit_graph_app(tmp.path());
    app.commit_graph_branches = vec![
        crate::git::GraphBranch {
            name: "o/feature".to_string(),
            full_ref: "refs/remotes/o/feature".to_string(),
            commit_hash: String::new(),
            is_remote: true,
            age_secs: 0,
        },
        crate::git::GraphBranch {
            name: "feature".to_string(),
            full_ref: "refs/heads/feature".to_string(),
            commit_hash: String::new(),
            is_remote: false,
            age_secs: 0,
        },
        crate::git::GraphBranch {
            name: "o/main".to_string(),
            full_ref: "refs/remotes/o/main".to_string(),
            commit_hash: String::new(),
            is_remote: true,
            age_secs: 0,
        },
    ];
    assert_eq!(
        app.pick_commit_graph_rail_branch(&["o/feature".into(), "feature".into()]),
        Some("feature".to_string()),
        "本地与远端同名候选时优先本地分支"
    );
    assert_eq!(
        app.pick_commit_graph_rail_branch(&["o/feature".into()]),
        Some("o/feature".to_string()),
        "只有远端分支时选远端分支"
    );
    assert_eq!(
        app.pick_commit_graph_rail_branch(&["missing".into(), "o/main".into()]),
        Some("o/main".to_string()),
        "未知名字后回退分支列表里已知的候选"
    );
    assert_eq!(
        app.pick_commit_graph_rail_branch(&["missing".into()]),
        None,
        "分支列表已加载时拒绝不在列表里的装饰"
    );
    app.commit_graph_branches.clear();
    assert_eq!(
        app.pick_commit_graph_rail_branch(&["missing".into()]),
        Some("missing".to_string()),
        "分支列表尚未加载时回退第一个候选"
    );
    assert_eq!(app.pick_commit_graph_rail_branch(&[]), None);
}

/// 在 Filter Branches 弹层里过滤分支（Show All 模式下只选 feature）时，
/// 重排到 lane 0 的 feature 分支线继续保持原来的 lane 1 颜色；再把 main 勾回
/// 全选时清除颜色固定恢复默认配色，随后只选 main 时 main 保持原色。
#[test]
fn commit_graph_filter_popup_keeps_branch_lane_colors() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit_dated = |message: &str, file: &str, ts: i64| {
        std::fs::write(p.join(file), format!("{message}\n")).unwrap();
        git_ok(p, &["add", file]);
        let date = format!("@{ts} +0000");
        let mut cmd = crate::test_git::test_git(p);
        cmd.env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .args(["commit", "-q", "-m", message]);
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "git commit {message}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let base = commit_dated("BASE", "base.txt", 1_700_000_000);
    git_ok(p, &["checkout", "-q", "-b", "feature", &base]);
    commit_dated("FEATURE1", "f1.txt", 1_700_000_060);
    commit_dated("FEATURE2", "f2.txt", 1_700_000_120);
    git_ok(p, &["checkout", "-q", "main"]);
    commit_dated("MAIN1", "m1.txt", 1_700_000_240);
    commit_dated("MAIN2", "m2.txt", 1_700_000_300);

    let opts = crate::git::CommitGraphOptions::default();
    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    app.commit_graph_options = opts.clone();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 100, &opts);
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();
    draw(&mut app, 110, 60);
    assert_eq!(app.commit_graph.lane_of_branch("main"), Some(0));
    assert_eq!(app.commit_graph.lane_of_branch("feature"), Some(1));
    let feature_color = app
        .commit_graph
        .branch_color_lane("feature")
        .expect("初始图含 feature 分支");
    assert_eq!(feature_color, 1, "feature 初始应是 lane 1 的颜色");

    // 打开 Filter Branches 弹层，输入 feature 并 Space：退出 Show All，只选 feature。
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(app.commit_filter.is_some(), "应打开 Filter Branches 弹层");
    for ch in "feature".chars() {
        press(&mut app, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    settle_only_branch_graph(&mut app, "Filter Branches 只选 feature");
    let selected: Vec<String> = app
        .commit_graph_options
        .selected_branches(&app.commit_graph_branches)
        .into_iter()
        .map(|b| b.name.clone())
        .collect();
    assert_eq!(selected, vec!["feature".to_string()]);
    let new_lane = app
        .commit_graph
        .lane_of_branch("feature")
        .expect("过滤后 feature tip 应在图中");
    assert_eq!(new_lane, 0, "只显示 feature 后主线应落到 lane 0");
    assert_eq!(
        app.commit_graph.branch_color_lane("feature"),
        Some(feature_color),
        "Filter Branches 过滤后 feature 分支线应保持原 lane 1 颜色"
    );
    assert_eq!(
        app.commit_graph.lane_color_override(),
        Some((new_lane, feature_color)),
        "lane 0 应映射回原 lane 1 颜色"
    );

    // 清空查询并搜 main：当前 unselected={main}，第一次 Space 把 main 勾回全选。
    for _ in 0.."feature".len() {
        press(&mut app, KeyCode::Backspace, KeyModifiers::NONE);
    }
    for ch in "main".chars() {
        press(&mut app, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    assert_eq!(app.commit_filter.as_ref().unwrap().selected, 1);
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(
        app.commit_graph_options.unselected.is_empty(),
        "勾回 main 后应恢复全选"
    );
    settle_only_branch_graph(&mut app, "Filter Branches 勾回全选");
    assert_eq!(
        app.commit_graph.lane_color_override(),
        None,
        "恢复全部分支后应清除颜色固定"
    );
    assert!(
        app.graph_branch_color_pins.is_empty(),
        "恢复全部分支后应清空颜色 pin"
    );
    assert_eq!(app.commit_graph.branch_color_lane("main"), Some(0));

    // 全选模式下再 Space：只选 main，main 保持原 lane 0 蓝色无需额外固定。
    press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    settle_only_branch_graph(&mut app, "Filter Branches 只选 main");
    let selected: Vec<String> = app
        .commit_graph_options
        .selected_branches(&app.commit_graph_branches)
        .into_iter()
        .map(|b| b.name.clone())
        .collect();
    assert_eq!(selected, vec!["main".to_string()]);
    assert_eq!(
        app.commit_graph.branch_color_lane("main"),
        Some(0),
        "只选 main 时保持原 lane 0 颜色"
    );
    assert_eq!(app.commit_graph.lane_color_override(), None);
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_filter.is_none());
}

/// 右键 COMMITS 分支连线选择 “Show Only This Branch”：只选中该线对应的
/// 单个分支并保持其原 lane 颜色；摘要文字区右键不出现新项；清除过滤恢复
/// 全部分支后颜色固定也清掉。
#[test]
fn commit_graph_rail_right_click_shows_only_branch_and_keeps_lane_color() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit_dated = |message: &str, file: &str, ts: i64| {
        std::fs::write(p.join(file), format!("{message}\n")).unwrap();
        git_ok(p, &["add", file]);
        let date = format!("@{ts} +0000");
        let mut cmd = crate::test_git::test_git(p);
        cmd.env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .args(["commit", "-q", "-m", message]);
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "git commit {message}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let base = commit_dated("BASE", "base.txt", 1_700_000_000);
    git_ok(p, &["checkout", "-q", "-b", "feature", &base]);
    commit_dated("FEATURE1", "f1.txt", 1_700_000_060);
    let feature2 = commit_dated("FEATURE2", "f2.txt", 1_700_000_120);
    git_ok(p, &["checkout", "-q", "main"]);
    commit_dated("MAIN1", "m1.txt", 1_700_000_240);
    commit_dated("MAIN2", "m2.txt", 1_700_000_300);

    let opts = crate::git::CommitGraphOptions::default();
    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    app.commit_graph_options = opts.clone();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 100, &opts);
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();
    app.graph_limit = crate::app::scm::COMMIT_GRAPH_LIMIT;
    draw(&mut app, 110, 60);

    let old_lane = app
        .commit_graph
        .lane_of_branch("feature")
        .expect("feature tip 应在图中");
    assert_eq!(old_lane, 1, "feature 应位于独立 lane 1");
    assert_eq!(app.commit_graph.lane_of_branch("main"), Some(0));

    // 1) 摘要文字区右键：只有普通提交菜单，不追加分支线菜单项。
    right_click_commit(&mut app, "FEATURE2");
    let labels = menu_labels(&app.context_menu.as_ref().expect("文字区右键菜单").items);
    assert!(
        !labels.iter().any(|l| l.contains("Show Only This Branch")),
        "摘要文字区不应出现 Show Only This Branch：{labels:?}"
    );
    assert!(labels
        .iter()
        .any(|l| l.starts_with("Show Only This Commit's Branch")));
    app.context_menu = None;

    // 2) 右键 feature 分支连线（字符图节点行下一行的 `│`），菜单追加
    //    “Show Only This Branch (feature)”。
    draw(&mut app, 110, 60);
    let area = app.commit_graph.last_area;
    let ys: Vec<u16> = (area.y..area.bottom())
        .filter(|&y| {
            app.commit_graph
                .commit_at(y)
                .is_some_and(|c| c.summary == "FEATURE2")
        })
        .collect();
    assert!(
        ys.len() >= 2,
        "字符图每条提交应有节点行与连线行：{ys:?}"
    );
    let click_x = area.x + 1 + old_lane as u16;
    let click_y = ys[1];
    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Right),
        click_x,
        click_y,
    ));
    let labels = menu_labels(&app.context_menu.as_ref().expect("分支连线右键菜单").items);
    assert!(
        labels.iter().any(|l| *l == "Show Only This Branch (feature)"),
        "分支连线菜单应追加 Show Only This Branch (feature)：{labels:?}"
    );
    pick_commit_menu(&mut app, None, "Show Only This Branch (feature)");
    settle_only_branch_graph(&mut app, "只显示分支连线 feature");

    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(feature2.as_str()),
        "此前未选中提交时定位到右键行的提交并保持选中"
    );
    let selected: Vec<&str> = app
        .commit_graph_options
        .selected_branches(&app.commit_graph_branches)
        .iter()
        .map(|b| b.name.as_str())
        .collect();
    assert_eq!(selected, vec!["feature"], "只选中分支连线对应的分支");
    assert!(!commits_show(&mut app, "MAIN2"));
    assert!(!commits_show(&mut app, "MAIN1"));
    assert!(commits_show(&mut app, "FEATURE2"));
    assert!(commits_show(&mut app, "BASE"));
    let new_lane = app
        .commit_graph
        .lane_of_branch("feature")
        .expect("过滤后 feature tip 仍在图中");
    assert_eq!(new_lane, 0, "只显示单分支后主线应落在 lane 0");
    assert_eq!(
        app.commit_graph.lane_color_override(),
        Some((new_lane, old_lane)),
        "分支主线应固定为原 lane 的颜色"
    );
    assert!(
        app.graph_branch_color_pins
            .iter()
            .any(|(name, color)| name == "feature" && *color == old_lane),
        "pins: {:?}",
        app.graph_branch_color_pins
    );

    // 3) 改回显示全部：全部分支都选中时清除颜色固定与 pin，恢复默认配色。
    app.commit_graph_options.unselected.clear();
    app.sync_commit_graph_header();
    app.reset_graph_window_for_filter();
    app.refresh_commit_graph();
    settle_only_branch_graph(&mut app, "恢复全部分支");
    assert_eq!(app.commit_graph.lane_color_override(), None);
    assert!(app.graph_branch_color_pins.is_empty());
    assert_eq!(
        app.commit_graph.lane_of_branch("feature"),
        Some(old_lane),
        "恢复全部分支后 feature 回到原 lane"
    );
    draw(&mut app, 110, 60);
    assert!(commits_show(&mut app, "MAIN2"));
}

/// Show Remote Branches 未选中时，Show Only This Branch 拒绝远端分支且不自动
/// 打开远端显示；已选中远端显示时只显示该远端分支并固定其颜色。
#[test]
fn commit_graph_rail_show_only_remote_branch_respects_show_remote_setting() {
    let (tmp, _tag1) = only_branch_repo();
    let p = tmp.path();
    let main1 = git_stdout(p, &["rev-parse", "release"]);
    let opts = crate::git::CommitGraphOptions::default();
    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.commit_graph_options = opts.clone();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 100, &opts);
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();
    app.commit_graph_options.show_remote_branches = false;
    draw(&mut app, 110, 44);

    // 关闭 Show Remote Branches：远端分支不显示，动作直接拒绝且不打开开关。
    app.show_only_graph_branch(&main1, "o/main", 2);
    assert_eq!(app.status, "No branch o/main");
    assert!(
        !app.commit_graph_options.show_remote_branches,
        "未选中 Show Remote Branches 时不应被自动打开"
    );
    assert!(app.graph_fetch.is_none(), "拒绝时不应触发图刷新");
    assert!(app.graph_branch_color_pins.is_empty());

    // 打开 Show Remote Branches 后再执行：只选中 o/main 并保持其颜色。
    app.commit_graph_options.show_remote_branches = true;
    app.show_only_graph_branch(&main1, "o/main", 2);
    settle_only_branch_graph(&mut app, "只显示远端分支 o/main");
    assert!(app.commit_graph_options.show_remote_branches);
    let selected: Vec<String> = app
        .commit_graph_options
        .selected_branches(&app.commit_graph_branches)
        .into_iter()
        .map(|b| b.name.clone())
        .collect();
    assert_eq!(selected, vec!["o/main".to_string()]);
    let lane = app
        .commit_graph
        .lane_of_branch("o/main")
        .expect("过滤后 o/main tip 应在图中");
    assert_eq!(app.commit_graph.lane_color_override(), Some((lane, 2)));
    assert!(app
        .graph_branch_color_pins
        .iter()
        .any(|(name, color)| name == "o/main" && *color == 2));

    // 关闭 Show Remote Branches 后 Show All：可见分支只剩本地并全部选中，
    // 同样应清除颜色固定与 pin，而不是因为被隐藏的远端分支长度不等而残留。
    app.commit_graph_options.show_remote_branches = false;
    app.commit_graph_options.unselected.clear();
    app.sync_commit_graph_header();
    app.reset_graph_window_for_filter();
    app.refresh_commit_graph();
    settle_only_branch_graph(&mut app, "关闭远端后 Show All 清除颜色固定");
    assert_eq!(
        app.commit_graph.lane_color_override(),
        None,
        "关闭远端后的 Show All 应清除 lane 颜色映射"
    );
    assert!(
        app.graph_branch_color_pins.is_empty(),
        "关闭远端后的 Show All 应清空颜色 pin"
    );
    assert_eq!(
        app.commit_graph.branch_color_lane("main"),
        app.commit_graph.lane_of_branch("main"),
        "main 应恢复默认 lane 配色而非残留固定色"
    );
}

/// 右键 merge 行侧面分支的合流角 `╮`（鼠标行提交属于 main，不在目标分支
/// 历史中）选择 “Show Only This Branch”：选中/回退目标用分支线节点提交
/// （feature tip），目标分支历史达到默认 400 条加载窗口上限时不会为鼠标行
/// 的外来提交反复扩图。
#[test]
fn commit_graph_rail_right_click_merge_row_targets_branch_tip_without_widening() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    std::fs::write(p.join("base.txt"), "BASE\n").unwrap();
    git_ok(p, &["add", "base.txt"]);
    git_ok(p, &["commit", "-q", "-m", "BASE"]);
    git_ok(p, &["checkout", "-q", "-b", "feature"]);
    for idx in 1..=401 {
        git_ok(p, &["commit", "-q", "--allow-empty", "-m", &format!("F{idx:03}")]);
    }
    let feature_tip = git_stdout(p, &["rev-parse", "HEAD"]);
    git_ok(p, &["checkout", "-q", "main"]);
    std::fs::write(p.join("main.txt"), "MAIN1\n").unwrap();
    git_ok(p, &["add", "main.txt"]);
    git_ok(p, &["commit", "-q", "-m", "MAIN1"]);
    git_ok(p, &["merge", "-q", "--no-ff", "-m", "MERGE", "feature"]);
    let merge_hash = git_stdout(p, &["rev-parse", "HEAD"]);

    let opts = crate::git::CommitGraphOptions::default();
    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Commits;
    app.commit_graph_options = opts.clone();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 100, &opts);
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();
    app.graph_limit = crate::app::scm::COMMIT_GRAPH_LIMIT;
    let old_lane = app
        .commit_graph
        .lane_of_branch("feature")
        .expect("feature tip 应在图中");
    assert_eq!(old_lane, 1, "feature 应是 merge 打开的独立 lane");
    app.commit_graph.select_working_tree();
    draw(&mut app, 110, 60);

    let area = app.commit_graph.last_area;
    let merge_y = (area.y..area.bottom())
        .find(|&y| {
            app.commit_graph
                .commit_at(y)
                .is_some_and(|c| c.hash == merge_hash)
        })
        .expect("MERGE 行应显示");
    let click_x = area.x + 1 + old_lane as u16;
    let hit = app
        .commit_graph
        .rail_branch_at(click_x, merge_y)
        .expect("MERGE 行的 feature lane 合流角应命中");
    assert_eq!(hit.candidates, vec!["feature".to_string()]);
    assert_eq!(
        hit.commit_hash, feature_tip,
        "连线命中应返回分支线节点提交（feature tip），不是鼠标行 MERGE"
    );
    assert_eq!(
        app.commit_graph.commit_at(merge_y).unwrap().hash,
        merge_hash,
        "鼠标行是 main 的 merge 提交"
    );

    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Right),
        click_x,
        merge_y,
    ));
    let labels = menu_labels(&app.context_menu.as_ref().expect("分支连线右键菜单").items);
    assert!(
        labels.iter().any(|l| *l == "Show Only This Branch (feature)"),
        "labels: {labels:?}"
    );
    pick_commit_menu(&mut app, None, "Show Only This Branch (feature)");
    assert_eq!(
        app.graph_center_pending,
        Some((feature_tip.clone(), Some(feature_tip.clone()))),
        "只显示分支的选中/回退目标应是分支线节点提交，而非 merge 行的 main 提交"
    );
    settle_only_branch_graph(&mut app, "右键 merge 行合流角只显示 feature");
    assert_eq!(
        app.graph_limit,
        crate::app::scm::COMMIT_GRAPH_LIMIT,
        "目标 feature tip 已在过滤图中，不应为鼠标行提交把窗口扩到 800/6400"
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(feature_tip.as_str()),
        "没有原选中提交时选中分支线节点提交 feature tip"
    );
    let selected: Vec<&str> = app
        .commit_graph_options
        .selected_branches(&app.commit_graph_branches)
        .iter()
        .map(|b| b.name.as_str())
        .collect();
    assert_eq!(selected, vec!["feature"]);
    assert!(!commits_show(&mut app, "MAIN1"));
    assert!(!commits_show(&mut app, "MERGE"));
    assert!(commits_show(&mut app, "F401"));
    let new_lane = app
        .commit_graph
        .lane_of_branch("feature")
        .expect("过滤后 feature tip 应在图中");
    assert_eq!(
        app.commit_graph.lane_color_override(),
        Some((new_lane, old_lane))
    );
}

/// Show Only This Commit's Branch 同时过滤到多个分支（MAIN1 的 main、
/// release）时，重排后每个仍保留的分支线都保持过滤前各自的颜色。
#[test]
fn commit_graph_show_only_commit_branch_keeps_each_branch_lane_color() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit_dated = |message: &str, file: &str, ts: i64| {
        std::fs::write(p.join(file), format!("{message}\n")).unwrap();
        git_ok(p, &["add", file]);
        let date = format!("@{ts} +0000");
        let mut cmd = crate::test_git::test_git(p);
        cmd.env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .args(["commit", "-q", "-m", message]);
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "git commit {message}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        git_stdout(p, &["rev-parse", "HEAD"])
    };
    let base = commit_dated("BASE", "base.txt", 1_700_000_000);
    git_ok(p, &["checkout", "-q", "-b", "side", &base]);
    commit_dated("SIDE", "side.txt", 1_700_000_120);
    git_ok(p, &["checkout", "-q", "main"]);
    let main1 = commit_dated("MAIN1", "main.txt", 1_700_000_060);
    git_ok(p, &["branch", "release", &main1]);

    let opts = crate::git::CommitGraphOptions::default();
    let mut app = commit_graph_app(p);
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Tree;
    app.commit_graph_options = opts.clone();
    let (commits, branches) = crate::git::commit_graph_with_options(p, 100, &opts);
    app.commit_graph_branches = branches;
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.sync_commit_graph_header();
    draw(&mut app, 110, 44);

    let kept = ["main", "release"];
    let before: Vec<(&str, usize)> = kept
        .iter()
        .map(|name| {
            (
                *name,
                app.commit_graph
                    .branch_color_lane(name)
                    .unwrap_or_else(|| panic!("初始图应包含分支 {name}")),
            )
        })
        .collect();
    assert_eq!(app.commit_graph.lane_of_branch("side"), Some(0));
    assert_eq!(app.commit_graph.lane_of_branch("main"), Some(1));
    let main_before = before[0].1;
    assert_eq!(
        main_before, 1,
        "fixture 里 main/release 初始应在 lane 1（过滤后才需要保持原色）：{before:?}"
    );

    right_click_commit(&mut app, "MAIN1");
    pick_show_only_branch_menu(&mut app, &kept);
    settle_only_branch_graph(&mut app, "过滤包含 MAIN1 的多分支并保持颜色");
    for (name, color) in &before {
        assert_eq!(
            app.commit_graph.branch_color_lane(name),
            Some(*color),
            "过滤后分支 {name} 应保持原颜色 lane {color}"
        );
    }
    let main_lane = app
        .commit_graph
        .lane_of_branch("main")
        .expect("过滤后 main tip 应在图中");
    assert_eq!(main_lane, 0, "多分支过滤后 main 主线应落到 lane 0");
    assert_eq!(
        app.commit_graph.lane_color_override(),
        Some((main_lane, main_before)),
        "lane 映射应把新 lane {main_lane} 映射回 main/release 原色 {main_before}"
    );
    assert_eq!(
        app.commit_graph.branch_color_lane("release"),
        Some(main_before),
        "同节点 release 分支保持同一原色"
    );
}

// ---------------------------------------------------------------------------
// COMMITS 短 commit 号列与按 commit 号或 commit message 查找弹层
// ---------------------------------------------------------------------------

/// 40 位可控 hash：以 `prefix` 开头、后面补 `0`。
fn find_hash(prefix: &str) -> String {
    let mut h = prefix.to_string();
    while h.len() < 40 {
        h.push('0');
    }
    h
}

fn find_commit(hash: &str, summary: &str, age_secs: i64) -> crate::git::GraphCommit {
    crate::git::GraphCommit {
        hash: hash.to_string(),
        short_hash: hash.chars().take(7).collect(),
        parents: Vec::new(),
        refs: Vec::new(),
        summary: summary.to_string(),
        author: "tester".to_string(),
        timestamp: crate::git::current_unix_seconds() - age_secs,
        age_secs,
    }
}

/// 受控 COMMITS 图的测试 App：6 条提交里 hash 前缀 `aa` 匹配前两条、`a`
/// 匹配前三条；摘要用于 commit message 搜索测试（alpha one/two、beta、
/// gamma、delta、epsilon），便于断言自动跳转、多匹配循环导航与空结果。
fn find_test_app() -> (tempfile::TempDir, App) {
    let (tmp, mut app) = commit_filter_app();
    let commits = [
        ("aa11", "alpha one"),
        ("aa22", "alpha two"),
        ("ab33", "beta"),
        ("bb44", "gamma"),
        ("cc55", "delta"),
        ("dd66", "epsilon"),
    ]
    .iter()
    .map(|(prefix, summary)| find_commit(&find_hash(prefix), summary, 7200))
    .collect();
    app.commit_graph.set_rows(crate::git::layout_graph(commits));
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    (tmp, app)
}

fn find_selected_hash(app: &App) -> Option<String> {
    app.commit_graph.selected_commit().map(|c| c.hash.clone())
}

fn assert_find_selected(app: &App, index: usize, prefix: &str, what: &str) {
    let popup = app.commit_find.as_ref().expect("查找弹层应打开");
    assert_eq!(popup.selected, index, "{what}：弹层选中下标");
    assert_eq!(
        find_selected_hash(app),
        Some(find_hash(prefix)),
        "{what}：图上选中提交"
    );
}

#[test]
fn commit_find_popup_input_jumps_and_navigates_all_keys() {
    let (_tmp, mut app) = find_test_app();
    app.commit_graph.collapsed = true;
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    assert!(app.commit_find.is_some(), "/ 应打开查找弹层");
    assert!(app.commit_filter.is_none());
    assert!(app.commit_settings.is_none());
    assert!(app.commit_branch_popup.is_none());
    assert!(
        !app.commit_graph.collapsed,
        "打开查找弹层应自动展开折叠的 COMMITS"
    );
    assert_eq!(app.source_control.keys, KeyStop::Commits);

    draw(&mut app, 110, 44);
    let popup = app.commit_find.as_ref().unwrap();
    assert_eq!(popup.last_rect.width, 64);
    assert_eq!(popup.last_rect.height, 12);
    assert!(popup.last_prev.width > 0 && popup.last_next.width > 0);
    assert_eq!(popup.last_list.height, 6);
    let screen = draw_screen(&mut app, 110, 44);
    for needle in [
        "Find Commit",
        "Commit hash or message...",
        "Type a commit hash or message",
        "↑ Prev",
        "↓ Next",
        "Enter next",
        "Esc close",
    ] {
        assert!(screen.contains(needle), "弹层缺少 {needle:?}：\n{screen}");
    }

    // 输入 `#a`（前导 # 强制仅查 hash 前缀）：匹配 aa11/aa22/ab33 三条，
    // 自动跳到并选中第一条。
    press(&mut app, KeyCode::Char('#'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "#a");
    assert_find_selected(&app, 0, "aa11", "输入 #a 自动跳到首个 hash 匹配");
    let screen = draw_screen(&mut app, 110, 44);
    assert!(screen.contains("1 / 3 matches"), "got:\n{screen}");
    assert!(
        screen.contains("alpha one"),
        "列表应显示匹配摘要：\n{screen}"
    );

    // 再输入一个 a：hash 前缀收窄到 aa11/aa22，仍选第一条。
    press(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "#aa");
    assert_find_selected(&app, 0, "aa11", "输入 #aa 自动跳到首个匹配");
    assert!(draw_screen(&mut app, 110, 44).contains("1 / 2 matches"));

    // Enter 下一个；Shift+Enter 上一个。
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_find_selected(&app, 1, "aa22", "Enter 下一个匹配");
    press(&mut app, KeyCode::Enter, KeyModifiers::SHIFT);
    assert_find_selected(&app, 0, "aa11", "Shift+Enter 上一个匹配");

    // F3 下一个；Shift+F3 与 Alt+F3（含 Shift+Alt）上一个，首尾循环。
    press(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_find_selected(&app, 1, "aa22", "F3 下一个匹配");
    press(&mut app, KeyCode::F(3), KeyModifiers::SHIFT);
    assert_find_selected(&app, 0, "aa11", "Shift+F3 上一个匹配");
    press(&mut app, KeyCode::F(3), KeyModifiers::ALT);
    assert_find_selected(&app, 1, "aa22", "Alt+F3 上一个匹配（回绕）");
    press(
        &mut app,
        KeyCode::F(3),
        KeyModifiers::SHIFT | KeyModifiers::ALT,
    );
    assert_find_selected(&app, 0, "aa11", "Shift+Alt+F3 上一个匹配");

    // 方向键、Tab/Shift+Tab、Ctrl+J/K/N/P 上下循环（2 条匹配，任一方向都切换）。
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_find_selected(&app, 1, "aa22", "Down 下一个匹配");
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_find_selected(&app, 0, "aa11", "Up 上一个匹配");
    press(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_find_selected(&app, 1, "aa22", "首项 Up 回绕到末项");
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_find_selected(&app, 0, "aa11", "Tab 下一个匹配");
    press(&mut app, KeyCode::BackTab, KeyModifiers::NONE);
    assert_find_selected(&app, 1, "aa22", "Shift+Tab 上一个匹配");
    for (code, mods, want_index, want_prefix, what) in [
        ('j', KeyModifiers::CONTROL, 0, "aa11", "Ctrl+J 下一个"),
        ('k', KeyModifiers::CONTROL, 1, "aa22", "Ctrl+K 上一个"),
        ('n', KeyModifiers::CONTROL, 0, "aa11", "Ctrl+N 下一个"),
        ('p', KeyModifiers::CONTROL, 1, "aa22", "Ctrl+P 上一个"),
        ('J', KeyModifiers::CONTROL, 0, "aa11", "Ctrl+Shift+J 下一个"),
        ('K', KeyModifiers::CONTROL, 1, "aa22", "Ctrl+Shift+K 上一个"),
    ] {
        press(&mut app, KeyCode::Char(code), mods);
        assert_find_selected(&app, want_index, want_prefix, what);
    }

    // 导航不改变查询文本。
    assert_eq!(app.commit_find.as_ref().unwrap().query, "#aa");
    assert_eq!(app.source_control.keys, KeyStop::Commits);
}

#[test]
fn commit_find_popup_searches_commit_messages_and_terms() {
    let (_tmp, mut app) = find_test_app();
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);

    // 不区分大小写搜索 commit message：ALPHA 匹配 alpha one / alpha two
    // 两条（两者 hash 都不以 alpha 开头），自动跳到并选中第一条。
    for ch in "ALPHA".chars() {
        press(&mut app, KeyCode::Char(ch), KeyModifiers::SHIFT);
    }
    assert_eq!(app.commit_find.as_ref().unwrap().query, "ALPHA");
    assert_find_selected(&app, 0, "aa11", "message 搜索自动跳到首个匹配");
    let screen = draw_screen(&mut app, 110, 44);
    assert!(screen.contains("1 / 2 matches"), "got:\n{screen}");
    assert!(
        screen.contains("alpha one") && screen.contains("alpha two"),
        "message 匹配列表应显示两条摘要：\n{screen}"
    );
    // 匹配来自 message 的列表同样支持下一个导航。
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_find_selected(&app, 1, "aa22", "message 搜索结果 Enter 下一个");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 多词：空格拆词、词序无关、忽略多余空白与大小写。
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    for ch in "  TWO   alpha ".chars() {
        let mods = if ch.is_ascii_uppercase() {
            KeyModifiers::SHIFT
        } else {
            KeyModifiers::NONE
        };
        press(&mut app, KeyCode::Char(ch), mods);
    }
    assert_eq!(app.commit_find.as_ref().unwrap().query, "  TWO   alpha ");
    assert_find_selected(&app, 0, "aa22", "多词 message 搜索词序无关");
    assert!(draw_screen(&mut app, 110, 44).contains("1 / 1 match"));
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 单字符 a：hash 前缀（aa11/aa22/ab33）与 message 子串（alpha one /
    // alpha two / beta / gamma / delta）合并、去重并保持图行顺序，共 5 条
    // （epsilon 不含 a）。
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
    assert_find_selected(&app, 0, "aa11", "hash 与 message 合并匹配首个 aa11");
    let screen = draw_screen(&mut app, 110, 44);
    assert!(screen.contains("1 / 5 matches"), "got:\n{screen}");
    for (index, prefix, what) in [
        (1, "aa22", "第二项 aa22"),
        (2, "ab33", "第三项 ab33（hash 与 message 同时命中只计一次）"),
        (3, "bb44", "第四项 bb44（仅 message 命中 gamma）"),
        (4, "cc55", "第五项 cc55（仅 message 命中 delta）"),
        (0, "aa11", "第五项之后循环回 aa11"),
    ] {
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert_find_selected(&app, index, prefix, what);
    }
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 前导 # 强制仅按 hash 前缀：#a 只匹配 3 条 hash（不含仅 message 命中
    // 的 gamma/delta）；#alpha 不命中 message，显示无匹配并保持当前选中。
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('#'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
    assert_find_selected(&app, 0, "aa11", "#a 仅按 hash 前缀选中 aa11");
    assert!(draw_screen(&mut app, 110, 44).contains("1 / 3 matches"));
    for ch in "lpha".chars() {
        press(&mut app, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    assert_eq!(app.commit_find.as_ref().unwrap().query, "#alpha");
    let screen = draw_screen(&mut app, 110, 44);
    assert!(screen.contains("No matching commits"), "got:\n{screen}");
    assert_find_selected(&app, 0, "aa11", "#alpha 不命中 message，保持当前选中");
}

#[test]
fn commit_find_popup_query_editing_matching_rules_and_close() {
    let (_tmp, mut app) = find_test_app();
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);

    // 大写与 `#` 前缀：忽略 `#` 且大小写不敏感。
    press(&mut app, KeyCode::Char('#'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('A'), KeyModifiers::SHIFT);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "#A");
    assert_find_selected(&app, 0, "aa11", "`#A` 匹配 3 条并选第一条");
    press(&mut app, KeyCode::Char('A'), KeyModifiers::SHIFT);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "#AA");
    assert_find_selected(&app, 0, "aa11", "`#AA` 匹配 2 条并选第一条");
    let screen = draw_screen(&mut app, 110, 44);
    assert!(screen.contains("#AA"), "输入行显示查询：\n{screen}");
    assert!(screen.contains("1 / 2 matches"), "got:\n{screen}");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_find.is_none(), "Esc 关闭查找弹层");

    // 完整 40 位 hash 精确匹配唯一提交。
    app.open_commit_find_popup();
    for ch in find_hash("aa22").chars() {
        press(&mut app, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    assert_eq!(app.commit_find.as_ref().unwrap().query, find_hash("aa22"));
    assert_find_selected(&app, 0, "aa22", "完整 40 位 hash 精确匹配");
    let screen = draw_screen(&mut app, 110, 44);
    assert!(screen.contains("1 / 1 match"), "got:\n{screen}");

    // 编辑与光标：Home/End/Left/Right、光标中间插入与 Delete、Backspace。
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    app.open_commit_find_popup();
    press(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
    assert_find_selected(&app, 0, "aa11", "aa 匹配 2 条");
    press(&mut app, KeyCode::Home, KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().cursor, 0);
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().cursor, 0);
    press(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().cursor, 1);
    press(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "axa");
    assert_eq!(app.commit_find.as_ref().unwrap().cursor, 2);
    assert_find_selected(&app, 0, "aa11", "无匹配时保持当前选中");
    let screen = draw_screen(&mut app, 110, 44);
    assert!(screen.contains("No matching commits"), "got:\n{screen}");
    // 光标在插入的 x 之后，先左移一格再 Delete 删除光标后的 x。
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().cursor, 1);
    press(&mut app, KeyCode::Delete, KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "aa");
    assert_eq!(app.commit_find.as_ref().unwrap().cursor, 1);
    assert_find_selected(&app, 0, "aa11", "删除中间字符恢复匹配并回到首个匹配");
    press(&mut app, KeyCode::End, KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().cursor, 2);
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    press(&mut app, KeyCode::Backspace, KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "a");
    assert_eq!(app.commit_find.as_ref().unwrap().cursor, 0);
    press(&mut app, KeyCode::Backspace, KeyModifiers::NONE);
    assert_eq!(
        app.commit_find.as_ref().unwrap().query,
        "a",
        "光标在开头退格无效"
    );

    // 控制键/修饰键不写入查询，也不触发其他快捷键。
    press(&mut app, KeyCode::Char('x'), KeyModifiers::CONTROL);
    press(&mut app, KeyCode::Char('y'), KeyModifiers::ALT);
    press(&mut app, KeyCode::Char('z'), KeyModifiers::SUPER);
    press(&mut app, KeyCode::F(12), KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "a");
    assert!(app.commit_find.is_some());

    // Esc 关闭后 COMMITS 的普通快捷键恢复。
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_find.is_none());
    assert!(!draw_screen(&mut app, 110, 44).contains("Find Commit"));
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(app.commit_filter.is_some(), "关闭查找后 f 恢复打开分支过滤");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_filter.is_none());
}

#[test]
fn commit_find_popup_mouse_buttons_rows_wheel_and_outside_close() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let (_tmp, mut app) = find_test_app();
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
    draw(&mut app, 110, 44);
    let (rect, input, list, prev, next) = {
        let p = app.commit_find.as_ref().unwrap();
        (
            p.last_rect,
            p.last_input,
            p.last_list,
            p.last_prev,
            p.last_next,
        )
    };
    assert!(rect.width >= 60 && rect.height == 12);
    assert_eq!(list.height, 6);
    assert!(prev.width > 0 && next.width > 0);
    let overlap = prev.x < next.x + next.width
        && next.x < prev.x + prev.width
        && prev.y < next.y + next.height
        && next.y < prev.y + prev.height;
    assert!(!overlap, "Prev 与 Next 按钮不应重叠：{prev:?} {next:?}");

    // 点击输入行内部不关闭、不改选中。
    left_click(&mut app, input.x + 2, input.y);
    assert!(app.commit_find.is_some());
    assert_find_selected(&app, 0, "aa11", "点击输入行不改选中");

    // 点击 Next / Prev 按钮循环切换匹配。
    left_click(&mut app, next.x + 1, next.y);
    assert_find_selected(&app, 1, "aa22", "点击 Next 按钮");
    left_click(&mut app, next.x + 1, next.y);
    assert_find_selected(&app, 0, "aa11", "点击 Next 按钮循环回第一个");
    left_click(&mut app, prev.x + 1, prev.y);
    assert_find_selected(&app, 1, "aa22", "点击 Prev 按钮回绕到最后一个");

    // 点击匹配列表第二行选中并跳转；点击列表空行不改变。
    draw(&mut app, 110, 44);
    let list = app.commit_find.as_ref().unwrap().last_list;
    left_click(&mut app, list.x + 2, list.y + 1);
    assert_find_selected(&app, 1, "aa22", "点击匹配列表第二行");
    left_click(&mut app, list.x + 2, list.y + 4);
    assert_find_selected(&app, 1, "aa22", "点击列表空行不改选中");

    // 滚轮在弹层内切换匹配。
    app.handle_mouse(mouse(MouseEventKind::ScrollDown, list.x + 1, list.y));
    assert_find_selected(&app, 0, "aa11", "滚轮向下下一个匹配");
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, list.x + 1, list.y));
    assert_find_selected(&app, 1, "aa22", "滚轮向上上一个匹配");

    // 左键/右键点击弹层外部都关闭。
    draw(&mut app, 110, 44);
    let rect = app.commit_find.as_ref().unwrap().last_rect;
    let outside_x = rect.x + rect.width + 2;
    let outside_y = rect.y + 2;
    assert!(outside_x < 110, "外部点击点应在屏幕内");
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Right),
        outside_x,
        outside_y,
    ));
    assert!(app.commit_find.is_none(), "右键点击外部关闭查找弹层");
    app.open_commit_find_popup();
    draw(&mut app, 110, 44);
    let rect = app.commit_find.as_ref().unwrap().last_rect;
    left_click(&mut app, rect.x + rect.width + 2, rect.y + 2);
    assert!(app.commit_find.is_none(), "左键点击外部关闭查找弹层");
}

#[test]
fn commit_find_popup_opens_from_icon_ctrl_f_and_stays_in_modal_layer() {
    let (_tmp, mut app) = find_test_app();
    draw(&mut app, 110, 44);
    let find = app.commit_graph.find_area;
    assert_eq!(find.width, 1, "标题行应画出查找入口");
    left_click(&mut app, find.x, find.y);
    assert!(app.commit_find.is_some(), "点击查找入口应打开弹层");
    assert!(app.gesture.is_none(), "点击查找入口不应开始拖拽");
    assert!(app.commit_filter.is_none() && app.commit_settings.is_none());
    assert!(!app.commit_graph.collapsed);
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // Ctrl+F 也能打开；打开后普通字母输入进查询，不触发过滤/刷新。
    press(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    assert!(app.commit_find.is_some(), "Ctrl+F 应打开查找弹层");
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "f");
    assert!(app.commit_filter.is_none(), "弹层内的 f 不穿透打开过滤");
    assert!(app.graph_fetch.is_none() && !app.graph_refetch_queued);
    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "fs");
    assert!(app.commit_settings.is_none());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 折叠态点击查找入口：自动展开并显示图。
    app.commit_graph.collapsed = true;
    draw(&mut app, 110, 44);
    let find = app.commit_graph.find_area;
    left_click(&mut app, find.x, find.y);
    assert!(app.commit_find.is_some());
    assert!(
        !app.commit_graph.collapsed,
        "折叠态点击查找入口应展开 COMMITS"
    );
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // COMMITS 不持有键盘或在非 Source Control 视图时，/ 与 Ctrl+F 不打开。
    app.source_control.keys = KeyStop::Message;
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    assert!(app.commit_find.is_none(), "消息框中的 / 不应打开查找");
    app.source_control.message.clear();
    app.source_control.keys = KeyStop::Commits;
    app.set_sidebar_view(SidebarView::Explorer);
    app.open_commit_find_popup();
    assert!(
        app.commit_find.is_none(),
        "非 Source Control 视图不能打开查找弹层"
    );
    app.set_sidebar_view(SidebarView::SourceControl);
    app.show_tree = false;
    app.open_commit_find_popup();
    assert!(app.commit_find.is_none(), "侧栏隐藏时不能打开查找弹层");
    app.show_tree = true;
    app.source_control.keys = KeyStop::Commits;
    draw(&mut app, 110, 44);
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    assert!(app.commit_find.is_some());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 标题行 tooltip：悬浮查找入口显示提示，弹层打开时隐藏提示。
    draw(&mut app, 110, 44);
    let find = app.commit_graph.find_area;
    app.pointer_cell = Some((find.x, find.y));
    let screen = draw_screen(&mut app, 110, 44);
    assert!(
        screen.contains("Find Commit (Ctrl+F)"),
        "悬浮查找入口应显示快捷键提示：\n{screen}"
    );
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    let screen = draw_screen(&mut app, 110, 44);
    assert!(
        screen.contains(" Find Commit "),
        "弹层应显示标题：\n{screen}"
    );
    assert!(
        !screen.contains("(Ctrl+F)"),
        "弹层打开时不应再显示入口 tooltip：\n{screen}"
    );
    app.pointer_cell = None;
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
}

#[test]
fn commit_find_popup_clears_on_other_popups_sidebar_switch_and_repo_switch() {
    let (_tmp, mut app) = find_test_app();

    // 打开过滤/设置弹层前先清掉查找弹层。
    app.open_commit_find_popup();
    assert!(app.commit_find.is_some());
    app.open_commit_filter_popup();
    assert!(app.commit_find.is_none(), "打开过滤弹层应关闭查找弹层");
    assert!(app.commit_filter.is_some());
    app.open_commit_find_popup();
    assert!(app.commit_filter.is_none(), "打开查找弹层应关闭过滤弹层");
    app.open_commit_settings_popup();
    assert!(app.commit_find.is_none(), "打开设置弹层应关闭查找弹层");
    assert!(app.commit_settings.is_some());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 离开 Source Control 的帧绘制会关闭查找弹层并要求清屏。
    app.open_commit_find_popup();
    assert!(app.commit_find.is_some());
    app.set_sidebar_view(SidebarView::Explorer);
    draw(&mut app, 110, 44);
    assert!(
        app.commit_find.is_none(),
        "离开 Source Control 后应关闭查找弹层"
    );
    assert!(!draw_screen(&mut app, 110, 44).contains("Find Commit"));

    // 切换仓库（重置过滤状态）清掉查找弹层。
    app.set_sidebar_view(SidebarView::SourceControl);
    app.open_commit_find_popup();
    assert!(app.commit_find.is_some());
    app.reset_commit_graph_filter();
    assert!(app.commit_find.is_none(), "切换仓库应关闭查找弹层");

    // merge 节点的 j 分支导航弹窗打开时同样清掉查找状态。
    let mut merge = find_commit(&find_hash("merge"), "merge commit", 0);
    let parent1 = find_hash("parent1");
    let parent2 = find_hash("parent2");
    merge.parents = vec![parent1.clone(), parent2.clone()];
    let mut p1 = find_commit(&parent1, "parent one", 0);
    p1.refs = Vec::new();
    let mut p2 = find_commit(&parent2, "parent two", 0);
    p2.refs = Vec::new();
    app.commit_graph
        .set_rows(crate::git::layout_graph(vec![merge, p1, p2]));
    app.commit_graph.select(0);
    app.commit_graph.collapsed = false;
    app.sidebar_view = SidebarView::SourceControl;
    app.show_tree = true;
    app.source_control.keys = KeyStop::Commits;
    app.commit_find = Some(crate::widgets::commit_find::CommitFindPopup::new());
    app.commit_graph_navigate(true);
    assert!(
        app.commit_branch_popup.is_some(),
        "merge 节点 j 导航应打开分支选择弹窗"
    );
    assert!(app.commit_find.is_none(), "打开分支选择弹窗应清掉查找弹层");
}

#[test]
fn commit_find_popup_paste_routes_to_query_and_protects_commit_message() {
    let (_tmp, mut app) = find_test_app();
    // 模拟真实场景：焦点在侧栏（非编辑区/终端），Source Control 提交消息框
    // 有未提交内容；未拦截时 bracketed paste 会落入消息框。
    app.focus = Pane::Tree;
    app.sidebar_view = SidebarView::SourceControl;
    app.show_tree = true;
    app.source_control.keys = KeyStop::Commits;
    app.source_control.message = String::from("KEEPMSG");
    app.source_control.message_cursor = "KEEPMSG".chars().count();

    // bracketed paste（Event::Paste → handle_paste）：控制字符被过滤后进入查询，
    // 自动跳到首个匹配，底层提交消息不变。
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    assert!(app.commit_find.is_some());
    app.handle_paste("aa11\n\t");
    assert_eq!(app.commit_find.as_ref().unwrap().query, "aa11");
    assert_eq!(app.commit_find.as_ref().unwrap().cursor, 4);
    assert_find_selected(&app, 0, "aa11", "bracketed paste 后查询自动跳转");
    assert_eq!(
        app.source_control.message, "KEEPMSG",
        "bracketed paste 不应写入提交消息框"
    );
    assert_eq!(app.source_control.message_cursor, 7);

    // 空/纯控制字符粘贴：弹层仍拦截，查询、选中和提交消息都不变。
    app.handle_paste("\n\t");
    assert_eq!(app.commit_find.as_ref().unwrap().query, "aa11");
    assert_find_selected(&app, 0, "aa11", "空粘贴不改变匹配选中");
    assert_eq!(app.source_control.message, "KEEPMSG");

    // 光标移到查询开头后粘贴：写在光标处，不追加到末尾；无匹配时保持原
    // 选中，退格恢复查询后重新跳到首个匹配。
    press(&mut app, KeyCode::Home, KeyModifiers::NONE);
    app.handle_paste("z");
    assert_eq!(app.commit_find.as_ref().unwrap().query, "zaa11");
    assert_eq!(app.commit_find.as_ref().unwrap().cursor, 1);
    assert_find_selected(&app, 0, "aa11", "粘贴后无匹配保持原选中");
    press(&mut app, KeyCode::Backspace, KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "aa11");
    assert_find_selected(&app, 0, "aa11", "退格恢复匹配后重新跳转");
    assert_eq!(app.source_control.message, "KEEPMSG");

    // Cmd/Ctrl+V 按键路径：Ctrl+V、Cmd(Super)+V、原始 0x16 与 Shift+Insert
    // 都读取剪贴板并写入查询，同时仍保护底层提交消息。
    app.clipboard_reader = || Some(String::from("aa22\n"));
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('v'), KeyModifiers::CONTROL);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "aa22");
    assert_eq!(app.commit_find.as_ref().unwrap().cursor, 4);
    assert_find_selected(&app, 0, "aa22", "Ctrl+V 粘贴后自动跳转");
    assert_eq!(app.source_control.message, "KEEPMSG");

    app.clipboard_reader = || Some(String::from("ab33"));
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('v'), KeyModifiers::SUPER);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "ab33");
    assert_find_selected(&app, 0, "ab33", "Cmd+V 粘贴后自动跳转");
    assert_eq!(app.source_control.message, "KEEPMSG");

    app.clipboard_reader = || Some(String::from("bb44"));
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('\u{16}'), KeyModifiers::NONE);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "bb44");
    assert_find_selected(&app, 0, "bb44", "原始 0x16 粘贴后自动跳转");
    assert_eq!(app.source_control.message, "KEEPMSG");

    app.clipboard_reader = || Some(String::from("cc55"));
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Insert, KeyModifiers::SHIFT);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "cc55");
    assert_find_selected(&app, 0, "cc55", "Shift+Insert 粘贴后自动跳转");
    assert_eq!(app.source_control.message, "KEEPMSG");

    // 粘贴 commit message（含控制字符）也会按 message 搜索并跳转。
    app.clipboard_reader = || Some(String::from("two alpha\n"));
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('v'), KeyModifiers::CONTROL);
    assert_eq!(app.commit_find.as_ref().unwrap().query, "two alpha");
    assert_find_selected(&app, 0, "aa22", "粘贴 commit message 搜索自动跳转");
    assert_eq!(app.source_control.message, "KEEPMSG");

    // 空剪贴板按键粘贴：弹层仍拦截，不关闭、不写入查询，也不落到提交消息。
    app.clipboard_reader = || Some(String::new());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('v'), KeyModifiers::CONTROL);
    assert!(app.commit_find.is_some(), "空剪贴板粘贴不应关闭查找弹层");
    assert_eq!(app.commit_find.as_ref().unwrap().query, "");
    assert_eq!(app.source_control.message, "KEEPMSG");
}

/// 构造带一次“双文件提交”的 Source Control 测试仓库：HEAD 提交了 a.py 与
/// b.py，工作区再把两者改成未暂存修改。返回 (app, 完整 hash, 短 hash)。
fn scm_changes_nav_app() -> (tempfile::TempDir, App, String, String) {
    use crate::git::{ChangeEntry, ChangeKind};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init_with_identity(root);
    std::fs::write(root.join("a.py"), "a1\n").unwrap();
    std::fs::write(root.join("b.py"), "b1\n").unwrap();
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-q", "-m", "seed"]);
    std::fs::write(root.join("a.py"), "a2\n").unwrap();
    std::fs::write(root.join("b.py"), "b2\n").unwrap();
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-q", "-m", "two files"]);
    let hash = git_stdout(root, &["rev-parse", "HEAD"]);
    let short = git_stdout(root, &["rev-parse", "--short", "HEAD"]);
    // 工作区未暂存修改，CHANGES 有两个文件。
    std::fs::write(root.join("a.py"), "a3\n").unwrap();
    std::fs::write(root.join("b.py"), "b3\n").unwrap();

    let mut app = App::new(root.to_path_buf()).unwrap();
    app.show_tree = true;
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.status.in_repo = true;
    app.source_control.status.branch = Some("main".into());
    app.source_control.entries = vec![
        ChangeEntry {
            path: "a.py".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "b.py".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
    ];
    (tmp, app, hash, short)
}

/// 在工作区 CHANGES 上按 F3/F2：从任意焦点（编辑器/侧栏）逐个打开下一个/
/// 上一个文件并保持焦点，首尾停留不回绕；带修饰键、无文件、隐藏侧栏或
/// 非 Source Control 视图时不接管。
#[test]
fn source_control_f2_f3_steps_changes_files_and_keeps_focus() {
    use crate::widgets::diff::DiffSource;
    let (_tmp, mut app, _hash, _short) = scm_changes_nav_app();
    let press_key = |app: &mut App, code: KeyCode, mods: KeyModifiers| {
        app.handle_key(key(code, mods)).unwrap();
    };
    let current_rel = |app: &App| -> Option<String> {
        match &app.editor.diff.as_ref()?.source {
            DiffSource::HeadVsWorking { rel, .. } => Some(rel.clone()),
            _ => None,
        }
    };

    // 编辑器焦点：F3 打开首个 a.py，焦点仍在编辑器；F3 到 b.py；再 F3 停留。
    app.focus = Pane::Editor;
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.selected_change, Some(0));
    assert_eq!(app.focus, Pane::Editor, "编辑器焦点下 F3 不移动焦点");
    assert_eq!(current_rel(&app).as_deref(), Some("a.py"));
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.selected_change, Some(1));
    assert_eq!(app.focus, Pane::Editor);
    assert_eq!(current_rel(&app).as_deref(), Some("b.py"));
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(
        app.source_control.selected_change,
        Some(1),
        "末尾 F3 不回绕"
    );
    assert_eq!(current_rel(&app).as_deref(), Some("b.py"));
    // F2 回到 a.py，再按停留。
    press_key(&mut app, KeyCode::F(2), KeyModifiers::NONE);
    assert_eq!(app.source_control.selected_change, Some(0));
    assert_eq!(app.focus, Pane::Editor);
    assert_eq!(current_rel(&app).as_deref(), Some("a.py"));
    press_key(&mut app, KeyCode::F(2), KeyModifiers::NONE);
    assert_eq!(
        app.source_control.selected_change,
        Some(0),
        "开头 F2 不回绕"
    );
    assert_eq!(current_rel(&app).as_deref(), Some("a.py"));

    // 侧栏焦点：F3 切到 b.py 后焦点仍在侧栏（不被抢到编辑器）。
    app.focus = Pane::Tree;
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.selected_change, Some(1));
    assert_eq!(app.focus, Pane::Tree, "侧栏焦点下 F3 不移动焦点");
    assert_eq!(current_rel(&app).as_deref(), Some("b.py"));

    // 带 Shift/Alt 修饰的 F2/F3 不被拦截（仍是 b.py）。
    for mods in [KeyModifiers::SHIFT, KeyModifiers::ALT] {
        press_key(&mut app, KeyCode::F(3), mods);
        assert_eq!(
            app.source_control.selected_change,
            Some(1),
            "F3 + {mods:?} 不应切换 CHANGES 文件"
        );
        press_key(&mut app, KeyCode::F(2), mods);
        assert_eq!(
            app.source_control.selected_change,
            Some(1),
            "F2 + {mods:?} 不应切换 CHANGES 文件"
        );
    }

    // 隐藏侧栏、切到 Explorer 视图时不切换。
    app.show_tree = false;
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.selected_change, Some(1));
    app.show_tree = true;
    app.sidebar_view = SidebarView::Explorer;
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.selected_change, Some(1));
    app.set_sidebar_view(SidebarView::SourceControl);

    // 工作区没有 CHANGES 文件时 F3 不接管。
    let saved = app.editor.path.clone();
    app.source_control.entries.clear();
    app.focus = Pane::Editor;
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.selected_change, Some(1));
    assert_eq!(app.editor.path, saved, "空 CHANGES 时 F3 不打开任何文件");
}

/// 冲突条目（打开 merge editor）走 F3/F2 时同样保持焦点不动；普通
/// 点击打开冲突文件仍聚焦编辑器。
#[test]
fn source_control_f3_on_conflicted_entry_keeps_sidebar_focus() {
    let tmp = tempfile::tempdir().unwrap();
    conflicted_repo(tmp.path());
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let idx = wait_for_conflicted_entry(&mut app);
    app.focus = Pane::Tree;
    let press_key = |app: &mut App, code: KeyCode, mods: KeyModifiers| {
        app.handle_key(key(code, mods)).unwrap();
    };
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.selected_change, Some(idx));
    assert_eq!(app.focus, Pane::Tree, "F3 打开冲突文件不移动焦点");
    assert!(
        app.editor.merge.is_some(),
        "F3 打开 merge editor：{}",
        app.status
    );
    assert_eq!(
        app.editor.path.as_deref().map(|p| p.file_name().unwrap()),
        Some(std::ffi::OsStr::new("shared.txt"))
    );
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.focus, Pane::Tree, "末尾再按 F3 保持焦点");
    app.open_source_control_entry(idx);
    assert_eq!(app.focus, Pane::Editor, "普通打开冲突文件仍聚焦编辑器");
}

/// 历史详情态的 F3/F2 同上：切换 detail.entries 的相邻文件并保持焦点；
/// CHANGES 标题箭头点击也走同一步进。
#[test]
fn source_control_f2_f3_and_arrows_step_detail_change_files() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crate::widgets::source_control::{CommitDetail, CommitDetailMessage, CommitDetailMode};
    let (_tmp, mut app, hash, short) = scm_changes_nav_app();

    let entries = vec![
        ChangeEntry {
            path: "a.py".into(),
            kind: ChangeKind::CommittedModified,
            ..Default::default()
        },
        ChangeEntry {
            path: "b.py".into(),
            kind: ChangeKind::CommittedModified,
            ..Default::default()
        },
    ];
    app.source_control.set_detail(CommitDetail {
        root: app.workspace_root().to_path_buf(),
        mode: CommitDetailMode::Single {
            hash: hash.clone(),
            short: short.clone(),
        },
        messages: vec![CommitDetailMessage {
            short: short.clone(),
            text: String::from("two files"),
        }],
        meta: None,
        entries: entries.clone(),
    });
    app.focus = Pane::Tree;
    let press_key = |app: &mut App, code: KeyCode, mods: KeyModifiers| {
        app.handle_key(key(code, mods)).unwrap();
    };

    // 详情态 F3：从无选中打开首个 a.py，焦点仍在侧栏；再 F3 到 b.py；停留。
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.detail_selected, Some(0));
    finish_git_view(&mut app, "detail F3 opens a.py diff");
    assert_eq!(app.focus, Pane::Tree, "侧栏焦点下详情 F3 不移动焦点");
    assert_eq!(app.status, format!("Showing a.py @ {short}"));
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.detail_selected, Some(1));
    finish_git_view(&mut app, "detail F3 opens b.py diff");
    assert_eq!(app.status, format!("Showing b.py @ {short}"));
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.detail_selected, Some(1), "末尾停留");
    assert_eq!(app.status, format!("Showing b.py @ {short}"));
    // F2 回到 a.py，再按停留。
    press_key(&mut app, KeyCode::F(2), KeyModifiers::NONE);
    assert_eq!(app.source_control.detail_selected, Some(0));
    finish_git_view(&mut app, "detail F2 opens a.py diff");
    assert_eq!(app.status, format!("Showing a.py @ {short}"));
    press_key(&mut app, KeyCode::F(2), KeyModifiers::NONE);
    assert_eq!(app.source_control.detail_selected, Some(0), "开头停留");
    assert_eq!(app.status, format!("Showing a.py @ {short}"));

    // 编辑器焦点下详情 F3 切换并保持编辑器焦点。
    app.focus = Pane::Editor;
    press_key(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    finish_git_view(&mut app, "detail F3 from editor focus");
    assert_eq!(app.source_control.detail_selected, Some(1));
    assert_eq!(app.focus, Pane::Editor, "编辑器焦点下详情 F3 不移动焦点");
    assert_eq!(app.status, format!("Showing b.py @ {short}"));

    // 点击 CHANGES 标题箭头：从 b.py 点 ↑ 回到 a.py；再点 ↑ 停留。
    draw(&mut app, 110, 44);
    let prev = app.source_control.changes_prev_btn;
    assert!(prev.width > 0, "详情态 CHANGES 绘制 ↑ 切换按钮");
    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        prev.x,
        prev.y,
    ));
    assert_eq!(app.source_control.detail_selected, Some(0));
    finish_git_view(&mut app, "detail CHANGES ↑ opens a.py diff");
    assert_eq!(app.status, format!("Showing a.py @ {short}"));
    draw(&mut app, 110, 44);
    let prev = app.source_control.changes_prev_btn;
    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        prev.x,
        prev.y,
    ));
    assert_eq!(
        app.source_control.detail_selected,
        Some(0),
        "开头 ↑ 点击停留"
    );

    // 退回到工作区后，点击工作区 CHANGES 的 ↓ 打开下一个文件。
    app.close_commit_detail();
    app.source_control.selected_change = None;
    app.focus = Pane::Editor;
    draw(&mut app, 110, 44);
    let next = app.source_control.changes_next_btn;
    assert!(next.width > 0, "工作区 CHANGES 绘制 ↓ 切换按钮");
    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        next.x,
        next.y,
    ));
    assert_eq!(app.source_control.selected_change, Some(0));
    assert!(
        matches!(
            &app.editor.diff.as_ref().map(|d| &d.source),
            Some(crate::widgets::diff::DiffSource::HeadVsWorking { rel, .. }) if rel == "a.py"
        ),
        "点击工作区 CHANGES ↓ 打开 a.py 的工作区 diff"
    );
}

/// 两个 commit 比较固定按提交时间老→新（与点击/参数顺序无关，相同时间保留
/// 调用方顺序），并保留点击时的 anchor/peer 角色；打开比较单文件 diff 时
/// 填充左右短号对应的 commit 元数据（消息、作者、时间）供 hover tips 使用。
#[test]
fn commit_compare_orders_by_commit_time_and_fills_commit_infos() {
    use crate::widgets::source_control::CommitDetailMode;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git_init_with_identity(p);
    let commit_at = |msgs: &[&str], author: &str, ts: i64| -> (String, String) {
        let date = format!("@{ts} +0800");
        let mut cmd = crate::test_git::test_git(p);
        cmd.env("GIT_AUTHOR_NAME", author)
            .env("GIT_AUTHOR_EMAIL", "a@b")
            .env("GIT_COMMITTER_NAME", author)
            .env("GIT_COMMITTER_EMAIL", "a@b")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .args(["commit", "-q", "-a"]);
        for m in msgs {
            cmd.args(["-m", m]);
        }
        assert!(
            cmd.status().unwrap().success(),
            "git commit {msgs:?} failed"
        );
        let full = git_stdout(p, &["rev-parse", "HEAD"]);
        let short = git_stdout(p, &["rev-parse", "--short", "HEAD"]);
        assert_eq!(
            git_stdout(p, &["show", "-s", "--format=%ct", "HEAD"]),
            ts.to_string()
        );
        (full, short)
    };

    std::fs::write(p.join("f.txt"), "one\n").unwrap();
    git_ok(p, &["add", "."]);
    let ts1 = 1_767_232_800_i64;
    let ts2 = ts1 + 86_400;
    let ts3 = ts2 + 86_400;
    let (_h1, _sh1) = commit_at(&["first commit"], "Alice", ts1);
    std::fs::write(p.join("f.txt"), "one\ntwo\n").unwrap();
    let (h2, sh2) = commit_at(&["second commit", "second body"], "Bob", ts2);
    std::fs::write(p.join("f.txt"), "one\ntwo\nthree\n").unwrap();
    let (h3, sh3) = commit_at(&["third commit", "third body"], "Carol", ts3);

    let mut app = commit_graph_app(p);
    // 反向点击：先选较新 s3 为基准，再比较较老 s2 → 仍老左新右。
    app.commit_graph.set_compare_anchor(&h3);
    app.open_commit_diff_between(&h3, &sh3, &h2, &sh2);
    finish_git_view(&mut app, "reverse-order compare s3..s2");
    assert_eq!(app.status, format!("Showing changes {sh2}..{sh3}"));
    let detail = app.source_control.detail.as_ref().expect("比较进入详情");
    match &detail.mode {
        CommitDetailMode::Compare {
            left,
            left_short,
            right,
            right_short,
        } => {
            assert_eq!(
                (left.as_str(), left_short.as_str()),
                (h2.as_str(), sh2.as_str())
            );
            assert_eq!(
                (right.as_str(), right_short.as_str()),
                (h3.as_str(), sh3.as_str())
            );
        }
        other => panic!("expected Compare detail, got {other:?}"),
    }
    assert_eq!(detail.messages.len(), 2);
    assert_eq!(detail.messages[0].short, sh2, "COMMIT 消息按老→新顺序");
    assert!(
        detail.messages[0].text.contains("second commit")
            && detail.messages[0].text.contains("second body"),
        "{:?}",
        detail.messages[0].text
    );
    assert_eq!(detail.messages[1].short, sh3);
    assert!(detail.messages[1].text.contains("third commit"));
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(h3.as_str()),
        "点击基准角色保持为调用方选定的 s3"
    );
    assert_eq!(
        app.commit_graph.compare_peer().map(|c| c.hash.as_str()),
        Some(h2.as_str()),
        "点击对象角色保持为调用方选定的 s2"
    );

    // 打开比较单文件 diff：左右标题与 commit 元数据按老→新填充。
    let focus_before = app.focus;
    app.open_commit_detail_entry_jump_focus(0, None, false);
    finish_git_view(&mut app, "open compare f.txt diff");
    assert_eq!(app.focus, focus_before, "focus_editor=false 不改焦点");
    let diff = app.editor.diff.as_ref().expect("比较单文件 diff 已打开");
    assert_eq!(
        diff.left_title.as_deref(),
        Some(format!("f.txt @ {sh2}").as_str())
    );
    assert_eq!(
        diff.right_title.as_deref(),
        Some(format!("f.txt @ {sh3}").as_str())
    );
    assert_eq!(diff.commit_infos.len(), 2);
    assert_eq!(diff.commit_infos[0].short, sh2);
    assert_eq!(diff.commit_infos[0].author, "Bob");
    assert_eq!(diff.commit_infos[0].timestamp, ts2);
    assert!(diff.commit_infos[0].message.contains("second commit"));
    assert!(diff.commit_infos[0].message.contains("second body"));
    assert!(
        diff.commit_infos[0]
            .hover_tip()
            .contains(&crate::git::commit_datetime_label(ts2)),
        "tips 使用北京时间"
    );
    assert_eq!(diff.commit_infos[1].short, sh3);
    assert_eq!(diff.commit_infos[1].author, "Carol");
    assert_eq!(diff.commit_infos[1].timestamp, ts3);
    assert!(diff.commit_infos[1].message.contains("third commit"));

    // 提交时间与拓扑相反（后提交的时间更早）：参数先新后老 → 仍老左新右。
    std::fs::write(p.join("f.txt"), "one\ntwo\nthree\nfour\n").unwrap();
    let (h4, sh4) = commit_at(&["fourth commit"], "Dan", ts3 + 200);
    std::fs::write(p.join("f.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
    let (h5, sh5) = commit_at(&["fifth commit"], "Eve", ts3 + 100);
    let reload_graph = |app: &mut App| {
        app.commit_graph
            .set_rows(crate::git::layout_graph(crate::git::commit_graph(p, 100)));
        draw(app, 110, 44);
    };
    reload_graph(&mut app);
    app.commit_graph.set_compare_anchor(&h4);
    app.open_commit_diff_between(&h4, &sh4, &h5, &sh5);
    finish_git_view(&mut app, "time-reversed compare s4..s5");
    let detail = app.source_control.detail.as_ref().unwrap();
    match &detail.mode {
        CommitDetailMode::Compare { left, right, .. } => {
            assert_eq!(
                (left.as_str(), right.as_str()),
                (h5.as_str(), h4.as_str()),
                "较老提交时间（h5）在左，较新（h4）在右，与拓扑/参数顺序无关"
            );
        }
        other => panic!("expected Compare detail, got {other:?}"),
    }

    // 相同提交时间：保留调用方给出的左右顺序。
    std::fs::write(p.join("f.txt"), "one\ntwo\nthree\nfour\nfive\nsix\n").unwrap();
    let (h6, sh6) = commit_at(&["sixth commit"], "Fay", ts3 + 300);
    std::fs::write(p.join("f.txt"), "one\ntwo\nthree\nfour\nfive\nsix\nseven\n").unwrap();
    let (h7, sh7) = commit_at(&["seventh commit"], "Gus", ts3 + 300);
    reload_graph(&mut app);
    app.commit_graph.set_compare_anchor(&h6);
    app.open_commit_diff_between(&h6, &sh6, &h7, &sh7);
    finish_git_view(&mut app, "same-time compare h6 first");
    let detail = app.source_control.detail.as_ref().unwrap();
    match &detail.mode {
        CommitDetailMode::Compare { left, right, .. } => {
            assert_eq!((left.as_str(), right.as_str()), (h6.as_str(), h7.as_str()));
        }
        other => panic!("expected Compare detail, got {other:?}"),
    }
    app.commit_graph.set_compare_anchor(&h7);
    app.open_commit_diff_between(&h7, &sh7, &h6, &sh6);
    finish_git_view(&mut app, "same-time compare h7 first");
    let detail = app.source_control.detail.as_ref().unwrap();
    match &detail.mode {
        CommitDetailMode::Compare { left, right, .. } => {
            assert_eq!(
                (left.as_str(), right.as_str()),
                (h7.as_str(), h6.as_str()),
                "相同提交时间保留调用方顺序"
            );
        }
        other => panic!("expected Compare detail, got {other:?}"),
    }

    // 单 commit 详情：单文件 diff 左右短号对应父提交与当前提交，均填入
    // commit_infos（供标题栏/标签栏悬停 tips）。
    click_commit_row(&mut app, "seventh commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "seventh commit detail");
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("进入单 commit 详情");
    assert_eq!(detail.mode.short_label(), sh7);
    assert!(
        detail.entries.iter().any(|e| e.path == "f.txt"),
        "{:?}",
        detail.entries
    );
    app.open_commit_detail_entry_jump_focus(0, None, false);
    finish_git_view(&mut app, "open single-commit f.txt diff");
    let diff = app
        .editor
        .diff
        .as_ref()
        .expect("单 commit 单文件 diff 已打开");
    assert_eq!(
        diff.left_title.as_deref(),
        Some(format!("f.txt @ {sh6}").as_str()),
        "单 commit 左为父提交短号"
    );
    assert_eq!(
        diff.right_title.as_deref(),
        Some(format!("f.txt @ {sh7}").as_str())
    );
    assert_eq!(diff.commit_infos.len(), 2);
    assert_eq!(diff.commit_infos[0].short, sh6);
    assert_eq!(diff.commit_infos[0].author, "Fay");
    assert!(diff.commit_infos[0].message.contains("sixth commit"));
    assert_eq!(diff.commit_infos[1].short, sh7);
    assert_eq!(diff.commit_infos[1].author, "Gus");
    assert!(diff.commit_infos[1].message.contains("seventh commit"));

    // Compare with Working Tree：工作区有改动时进入 working tree 详情；
    // 单文件 diff 只有左侧 commit 版本填入 commit_infos（working tree 非
    // Git 来源被跳过）。
    std::fs::write(
        p.join("f.txt"),
        "one\ntwo\nthree\nfour\nfive\nsix\nseven\nworking\n",
    )
    .unwrap();
    app.open_commit_diff_against_working_tree(&h7, &sh7);
    finish_git_view(&mut app, "h7 vs working tree detail");
    let detail = app
        .source_control
        .detail
        .as_ref()
        .expect("进入 working tree 详情");
    assert!(
        matches!(&detail.mode, CommitDetailMode::WorkingTree { .. }),
        "{:?}",
        detail.mode
    );
    let entry_idx = detail
        .entries
        .iter()
        .position(|e| e.path == "f.txt")
        .expect("working tree 比较包含 f.txt");
    app.open_commit_detail_entry_jump_focus(entry_idx, None, false);
    finish_git_view(&mut app, "open working-tree f.txt diff");
    let diff = app
        .editor
        .diff
        .as_ref()
        .expect("working tree 单文件 diff 已打开");
    assert_eq!(
        diff.left_title.as_deref(),
        Some(format!("f.txt @ {sh7}").as_str())
    );
    assert_eq!(
        diff.right_title.as_deref(),
        Some("f.txt @ working tree"),
        "右侧是 working tree，不是 commit"
    );
    assert_eq!(
        diff.commit_infos.len(),
        1,
        "working tree 侧不填 commit 元数据"
    );
    assert_eq!(diff.commit_infos[0].short, sh7);
    assert_eq!(diff.commit_infos[0].author, "Gus");
    assert_eq!(diff.commit_infos[0].timestamp, ts3 + 300);
    assert!(diff.commit_infos[0].message.contains("seventh commit"));
}

/// Source Control 工作区的鼠标滚轮分派：指针在 COMMIT 消息框上滚动消息
/// 本身并首尾 clamp（不滚动 CHANGES），在 CHANGES 列表上滚动列表（不影响
/// 消息）；滚轮后保持位置，编辑时恢复光标跟随。
#[test]
fn source_control_mouse_wheel_routes_message_and_changes() {
    use crossterm::event::MouseEventKind;

    let tmp = make_committed_repo();
    for i in 1..=20 {
        assert!(git_succeeds(
            tmp.path(),
            &[
                "commit",
                "--allow-empty",
                "-q",
                "-m",
                &format!("wheel history {i:02}"),
            ],
        ));
    }
    for i in 1..=12 {
        std::fs::write(tmp.path().join(format!("wheel_{i:02}.txt")), b"x\n").unwrap();
    }
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    assert!(
        wait_for_changes(&mut app, |a| a.source_control.entries.len() >= 12),
        "CHANGES 应加载到 12 个改动文件"
    );
    app.commit_graph
        .set_rows(crate::git::layout_graph(crate::git::commit_graph(
            tmp.path(),
            100,
        )));
    let message = (1..=12)
        .map(|n| format!("commit line {n:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    app.source_control.clear_message();
    app.source_control.insert_str(&message);
    let cursor = app.source_control.message_cursor;

    draw(&mut app, 120, 24);
    let input = app.source_control.last_input_area;
    let list = app.source_control.last_list_area;
    assert!(input.height >= 3, "消息框至少显示 1 行内容：{:?}", input);
    assert!(list.height >= 1, "CHANGES 区域应可见");
    let rows = usize::from(input.height.saturating_sub(2));
    let max_scroll = 12usize.saturating_sub(rows);
    assert!(max_scroll >= 3, "12 行消息应可滚动：rows={rows}");
    assert_eq!(
        app.source_control.message_line_scroll, max_scroll,
        "光标末尾自动贴底"
    );
    assert_eq!(app.source_control.message_scroll_detached, false);
    assert!(
        app.commit_graph.last_area.height >= 2,
        "COMMITS 区域应绘制出来：{:?}",
        app.commit_graph.last_area
    );

    // 消息框上向上滚轮：只滚动消息，CHANGES 不动。
    let list_scroll_before_message_wheel = app.source_control.scroll;
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, input.x + 2, input.y + 1));
    let wheel_scroll = max_scroll.saturating_sub(3);
    assert_eq!(app.source_control.message_line_scroll, wheel_scroll);
    assert!(app.source_control.message_scroll_detached);
    assert_eq!(
        app.source_control.scroll, list_scroll_before_message_wheel,
        "消息框滚轮不应滚动 CHANGES"
    );
    assert_eq!(app.source_control.message_cursor, cursor, "滚轮不移动光标");
    assert_eq!(app.source_control.message, message, "滚轮不修改消息");
    // 重新渲染保持滚轮位置，不被光标行拉回。
    draw(&mut app, 120, 24);
    assert_eq!(app.source_control.message_line_scroll, wheel_scroll);
    let screen = draw_screen(&mut app, 120, 24);
    let first_visible = format!("commit line {:02}", wheel_scroll + 1);
    assert!(screen.contains(&first_visible), "{screen}");
    assert!(!screen.contains("commit line 12"), "{screen}");

    // 滚到顶 / 底都 clamp。
    for _ in 0..6 {
        app.handle_mouse(mouse(MouseEventKind::ScrollUp, input.x + 2, input.y + 1));
    }
    assert_eq!(app.source_control.message_line_scroll, 0);
    for _ in 0..6 {
        app.handle_mouse(mouse(MouseEventKind::ScrollDown, input.x + 2, input.y + 1));
    }
    assert_eq!(app.source_control.message_line_scroll, max_scroll);
    assert_eq!(app.source_control.scroll, list_scroll_before_message_wheel);

    // CHANGES 上向下滚轮：只滚动列表，消息滚动位置不变。
    app.handle_mouse(mouse(MouseEventKind::ScrollDown, list.x + 2, list.y + 1));
    assert_eq!(app.source_control.message_line_scroll, max_scroll);
    let changes_scroll = app.source_control.scroll;
    assert!(changes_scroll > 0, "CHANGES 应滚动，实际滚动量为 0");
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, list.x + 2, list.y + 1));
    assert_eq!(app.source_control.scroll, changes_scroll.saturating_sub(3));
    assert_eq!(app.source_control.message_line_scroll, max_scroll);

    // COMMITS 图区域滚轮：只滚动提交图，消息与 CHANGES 都不动。
    let graph = app.commit_graph.last_area;
    let list_scroll_before_graph = app.source_control.scroll;
    assert_eq!(app.commit_graph.scroll_offset(), 0);
    app.handle_mouse(mouse(MouseEventKind::ScrollDown, graph.x + 2, graph.y + 1));
    assert!(
        app.commit_graph.scroll_offset() > 0,
        "COMMITS 图应滚动，实际滚动量为 0"
    );
    assert_eq!(app.source_control.message_line_scroll, max_scroll);
    assert_eq!(app.source_control.scroll, list_scroll_before_graph);
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, graph.x + 2, graph.y + 1));
    assert_eq!(app.commit_graph.scroll_offset(), 0);
    assert_eq!(app.source_control.message_line_scroll, max_scroll);
    assert_eq!(app.source_control.scroll, list_scroll_before_graph);

    // 在消息框上滚动后再编辑：恢复光标跟随，末行重新可见。
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, input.x + 2, input.y + 1));
    assert!(app.source_control.message_line_scroll < max_scroll);
    app.source_control.insert_char('!');
    assert!(!app.source_control.message_scroll_detached);
    draw(&mut app, 120, 24);
    assert_eq!(app.source_control.message_line_scroll, max_scroll);
}

/// 历史详情态的鼠标滚轮分派：只读 COMMIT 消息框上滚动消息并 clamp，
/// CHANGES 区域上滚动详情文件列表，两者互不干扰。
#[test]
fn source_control_mouse_wheel_in_commit_detail_scrolls_message_and_changes() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crate::widgets::source_control::{CommitDetail, CommitDetailMessage, CommitDetailMode};
    use crossterm::event::MouseEventKind;

    let tmp = make_committed_repo();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.set_sidebar_view(SidebarView::SourceControl);
    wait_for_changes(&mut app, |a| a.source_control.status_known);
    let message = (1..=12)
        .map(|i| format!("detail line {i:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    app.source_control.set_detail(CommitDetail {
        root: tmp.path().to_path_buf(),
        mode: CommitDetailMode::Single {
            hash: "1".repeat(40),
            short: "1111111".into(),
        },
        messages: vec![CommitDetailMessage {
            short: "1111111".into(),
            text: message,
        }],
        meta: None,
        entries: (1..=80)
            .map(|i| ChangeEntry {
                path: format!("file{i:02}.txt").into(),
                kind: ChangeKind::CommittedModified,
                ..Default::default()
            })
            .collect(),
    });
    app.source_control.detail_message_rows = Some(2);
    draw(&mut app, 120, 40);
    let input = app.source_control.last_input_area;
    let list = app.source_control.last_list_area;
    assert_eq!(input.height, 4, "2 行内容 + 上下边框");
    assert!(list.height >= 1, "详情 CHANGES 区域应可见");
    assert_eq!(app.source_control.detail_message_scroll, 0);
    assert_eq!(app.source_control.detail_scroll, 0);

    // 只读消息框上向下滚轮，CHANGES 不动；首尾 clamp。
    app.handle_mouse(mouse(MouseEventKind::ScrollDown, input.x + 2, input.y + 1));
    assert_eq!(app.source_control.detail_message_scroll, 3);
    assert_eq!(app.source_control.detail_scroll, 0);
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, input.x + 2, input.y + 1));
    assert_eq!(app.source_control.detail_message_scroll, 0);
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, input.x + 2, input.y + 1));
    assert_eq!(
        app.source_control.detail_message_scroll, 0,
        "顶部不越过首行"
    );
    for _ in 0..10 {
        app.handle_mouse(mouse(MouseEventKind::ScrollDown, input.x + 2, input.y + 1));
    }
    assert_eq!(
        app.source_control.detail_message_scroll, 10,
        "12 行内容、2 行视口 -> 最大滚动 10"
    );
    assert_eq!(app.source_control.detail_scroll, 0);

    // CHANGES 区域上滚轮只滚详情文件列表，消息滚动位置不变。
    app.handle_mouse(mouse(MouseEventKind::ScrollDown, list.x + 2, list.y + 1));
    assert_eq!(app.source_control.detail_message_scroll, 10);
    let files_scroll = app.source_control.detail_scroll;
    assert!(files_scroll > 0, "详情 CHANGES 应滚动，实际滚动量为 0");
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, list.x + 2, list.y + 1));
    assert_eq!(
        app.source_control.detail_scroll,
        files_scroll.saturating_sub(3)
    );
    assert_eq!(app.source_control.detail_message_scroll, 10);
}

/// `Ctrl+Alt+G` / `Cmd+Opt+G` 快捷键判定：只接受 Ctrl/Cmd + Alt 组合的 G
/// （大小写均可），带 Shift、缺少 Alt 或其它键一律不匹配；命令注册表与
/// 平台化快捷键显示；快捷键、命令面板命令、侧栏点击都走同一条打开路径，
/// 非 Git 仓库不打开，重复打开复用已有 COMMITS 标签。
#[test]
fn open_commits_in_editor_shortcut_command_and_reuse() {
    // 判定矩阵：编码层（kitty CSI-u、Meta+Ctrl、xterm modifyOtherKeys）都还原
    // 成带 CONTROL/SUPER + ALT 的 Char('g'|'G')。
    for c in ['g', 'G'] {
        for mods in [
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyModifiers::SUPER | KeyModifiers::ALT,
            KeyModifiers::CONTROL | KeyModifiers::SUPER | KeyModifiers::ALT,
        ] {
            assert!(
                is_open_commits_in_editor_key(key(KeyCode::Char(c), mods)),
                "{c:?} + {mods:?} 应匹配"
            );
        }
        for mods in [
            KeyModifiers::NONE,
            KeyModifiers::CONTROL,
            KeyModifiers::SUPER,
            KeyModifiers::ALT,
            KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT,
            KeyModifiers::SUPER | KeyModifiers::ALT | KeyModifiers::SHIFT,
        ] {
            assert!(
                !is_open_commits_in_editor_key(key(KeyCode::Char(c), mods)),
                "{c:?} + {mods:?} 不应匹配"
            );
        }
    }
    assert!(!is_open_commits_in_editor_key(key(
        KeyCode::Char('h'),
        KeyModifiers::CONTROL | KeyModifiers::ALT
    )));
    assert!(!is_open_commits_in_editor_key(key(
        KeyCode::Enter,
        KeyModifiers::CONTROL | KeyModifiers::ALT
    )));

    // 命令注册表：id/title/平台化 hint 与 F1 同步。
    use crate::widgets::command_palette::{ALL_COMMANDS, Command, platform_hint};
    let cmd = Command::GitOpenCommitsInEditor;
    assert_eq!(cmd.id(), "git_open_commits_in_editor");
    assert_eq!(cmd.title(), "Git: Open COMMITS in Editor");
    assert!(ALL_COMMANDS.contains(&cmd), "命令应出现在命令面板注册表");
    let hint = platform_hint(cmd.keybinding_hint());
    if cfg!(target_os = "macos") {
        assert_eq!(hint, "Cmd+Opt+G");
    } else {
        assert_eq!(hint, "Ctrl+Alt+G");
    }
    let f1 = crate::widgets::shortcuts::SHORTCUT_GROUPS
        .iter()
        .flat_map(|g| g.entries.iter())
        .find(|e| e.handler == "is_open_commits_in_editor_key")
        .expect("F1 快捷键表应列出 Ctrl+Alt+G");
    assert!(f1.keys.contains("Alt+G"), "F1 keys: {:?}", f1.keys);

    // 真实仓库 + 已打开文件：焦点在侧栏时按 Ctrl+Alt+G 也能打开。
    let (tmp, mut app) = commit_filter_app();
    app.vim.enabled = false;
    let notes = tmp.path().join("app.txt");
    app.editor.open_pinned(&notes).unwrap();
    app.focus = Pane::Tree;
    app.sidebar_view = SidebarView::SourceControl;
    app.source_control.keys = KeyStop::Commits;
    draw(&mut app, 110, 44);
    assert_eq!(app.editor.tab_count(), 1);
    assert!(!app.editor.commit_graph_view);

    press(
        &mut app,
        KeyCode::Char('g'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    assert!(
        app.editor.commit_graph_view,
        "Ctrl+Alt+G 打开编辑器 COMMITS"
    );
    assert_eq!(app.editor.path.as_deref(), Some(Path::new("COMMITS")));
    assert_eq!(app.editor.tab_count(), 2);
    assert_eq!(app.focus, Pane::Editor);
    assert_eq!(app.status, "Opened COMMITS in Editor");
    assert!(!app.commit_graph.collapsed);

    // 再次使用 Cmd+Opt+G 编码：复用已有标签，不新建。
    press(
        &mut app,
        KeyCode::Char('G'),
        KeyModifiers::SUPER | KeyModifiers::ALT,
    );
    assert_eq!(app.editor.tab_count(), 2, "重复打开复用已有 COMMITS 标签");
    assert_eq!(app.editor.active_index(), 1);

    // 折叠后通过命令面板命令打开：展开图并复用标签。
    app.commit_graph.collapsed = true;
    app.run_command(cmd);
    assert!(!app.commit_graph.collapsed, "打开 COMMITS 时应展开图");
    assert!(app.editor.commit_graph_view);
    assert_eq!(app.editor.tab_count(), 2);
    assert_eq!(app.status, "Opened COMMITS in Editor");

    // 关闭后再次运行命令：重新创建并激活 COMMITS 标签。
    app.request_close_tab(app.editor.active_index());
    assert!(!app.editor.commit_graph_view, "关闭后回到文件标签");
    assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));
    app.run_command(cmd);
    assert!(app.editor.commit_graph_view, "命令重新打开 COMMITS");
    assert_eq!(app.editor.tab_count(), 2);

    // 非 Git 仓库：快捷键与命令都不打开 COMMITS，也不改写状态栏。
    let empty = tempfile::tempdir().unwrap();
    let mut idle = App::new(empty.path().to_path_buf()).unwrap();
    idle.source_control.status.in_repo = false;
    let before_tabs = idle.editor.tab_count();
    idle.run_command(cmd);
    assert!(
        !idle.editor.commit_graph_view,
        "不在 Git 仓库时不应打开 COMMITS 标签"
    );
    assert_eq!(idle.editor.tab_count(), before_tabs);
    assert_ne!(idle.status, "Opened COMMITS in Editor");
}

/// 侧栏 COMMITS 标题行 `?` 左侧的 `↗`：位置（不在顶部 SOURCE CONTROL
/// 标题行）、命中区与 tooltip、点击打开编辑器 COMMITS 后隐藏侧栏 COMMITS、
/// 关闭标签后恢复侧栏与 `↗`；编辑器自己的标题行不再重复画 `↗`。
#[test]
fn commit_graph_open_editor_button_hover_click_and_sidebar_restore() {
    let (tmp, mut app) = commit_filter_app();
    app.vim.enabled = false;
    let notes = tmp.path().join("app.txt");
    app.editor.open_pinned(&notes).unwrap();
    app.focus = Pane::Tree;
    draw(&mut app, 110, 44);

    let open = app.commit_graph.open_editor_area;
    let filter = app.commit_graph.filter_area;
    let find = app.commit_graph.find_area;
    let settings = app.commit_graph.settings_area;
    assert_eq!((open.width, open.height), (1, 1), "侧栏标题行显示 ↗");
    assert_eq!(open.x + 2, find.x, "↗ 在查找按钮左侧并空一格");
    assert_eq!(find.x + 2, settings.x, "查找在齿轮左侧并空一格");
    assert!(
        filter.x < open.x && filter.x + filter.width <= open.x,
        "过滤热区延伸到 ↗ 左侧且不覆盖它"
    );
    assert!(
        open.y > app.source_control.header_refresh_btn.y,
        "↗ 位于 COMMITS 标题行，不在 SOURCE CONTROL 顶部标题行"
    );
    assert!(app.commit_graph.click_open_editor_button(open.x, open.y));
    assert!(!app.commit_graph.click_open_editor_button(filter.x, open.y));
    assert!(!app.commit_graph.click_find_button(open.x, open.y));

    let screen = draw_screen(&mut app, 110, 44);
    let header = screen
        .lines()
        .nth(open.y as usize)
        .unwrap_or_default()
        .to_string();
    assert!(
        header.contains("COMMITS") && header.contains('↗'),
        "COMMITS 标题行应画出 ↗：{header:?}"
    );
    let source_control_title = screen
        .lines()
        .find(|l| l.contains("SOURCE CONTROL"))
        .unwrap_or_else(|| panic!("找不到 SOURCE CONTROL 顶部标题行：\n{screen}"));
    assert!(
        !source_control_title.contains('↗'),
        "SOURCE CONTROL 顶部标题行不应再画 ↗：{source_control_title:?}"
    );

    // 悬浮 ↗：显示带平台化快捷键的 tooltip。
    app.pointer_cell = Some((open.x, open.y));
    let screen = draw_screen(&mut app, 110, 44);
    let hint = crate::widgets::command_palette::platform_hint(
        crate::widgets::command_palette::Command::GitOpenCommitsInEditor.keybinding_hint(),
    );
    let expected = format!("Open COMMITS in Editor ({hint})");
    assert!(
        screen.contains(&expected),
        "悬浮 ↗ 应显示 {expected:?} tooltip：\n{screen}"
    );
    app.pointer_cell = None;

    // 点击 ↗：打开编辑器 COMMITS 标签，焦点交给编辑区。
    draw(&mut app, 110, 44);
    left_click(&mut app, open.x, open.y);
    assert!(app.editor.commit_graph_view);
    assert_eq!(app.status, "Opened COMMITS in Editor");
    assert_eq!(app.focus, Pane::Editor);
    assert_eq!(app.editor.tab_count(), 2);

    // 编辑器活动时侧栏隐藏 COMMITS；编辑器标题行不画 ↗，几何来自编辑器区。
    draw(&mut app, 110, 44);
    assert!(app.source_control.commits_hidden, "活动时侧栏隐藏 COMMITS");
    assert_eq!(
        app.commit_graph.open_editor_area,
        Rect::default(),
        "编辑器里的 COMMITS 标题行不重复画 ↗"
    );
    assert!(app.commit_graph.last_area.x > 0, "最终命中几何来自编辑器区");
    let editor_screen = draw_screen(&mut app, 110, 44);
    let editor_header = editor_screen
        .lines()
        .nth(app.commit_graph.filter_area.y as usize)
        .unwrap_or_default();
    assert!(
        editor_header.contains("COMMITS") && !editor_header.contains('↗'),
        "编辑器 COMMITS 标题行应显示 COMMITS 且没有 ↗：{editor_header:?}"
    );

    // 非 Vim 模式 Ctrl+W 关闭标签：回到文件标签，侧栏恢复 COMMITS 与 ↗。
    press(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(!app.editor.commit_graph_view);
    assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));
    let screen = draw_screen(&mut app, 110, 44);
    assert!(
        !app.source_control.commits_hidden,
        "关闭标签后侧栏恢复 COMMITS"
    );
    assert_eq!(app.commit_graph.open_editor_area.width, 1, "侧栏重新画 ↗");
    let restored = screen
        .lines()
        .nth(app.commit_graph.open_editor_area.y as usize)
        .unwrap_or_default();
    assert!(
        restored.contains('↗') && restored.contains("COMMITS"),
        "恢复后的侧栏 COMMITS 标题行应有 ↗：{restored:?}"
    );

    // 再次点击 ↗：已有的 COMMITS 标签被复用而不是新建。
    draw(&mut app, 110, 44);
    let open = app.commit_graph.open_editor_area;
    left_click(&mut app, open.x, open.y);
    assert!(app.editor.commit_graph_view);
    assert_eq!(app.editor.tab_count(), 2, "复用已有 COMMITS 标签");
}

/// 编辑器 COMMITS 标签页里的键盘：f/s///Ctrl+F/r 全部走提交图；Tab /
/// BackTab 不把键盘交回侧栏、不离开编辑器也不写进文本缓冲区；方向键
/// 选中并同步详情。
#[test]
fn commit_graph_editor_keys_route_to_graph_and_tab_stays_in_graph() {
    let (tmp, mut app) = commit_filter_app();
    app.vim.enabled = false;
    let notes = tmp.path().join("app.txt");
    app.editor.open_pinned(&notes).unwrap();
    draw(&mut app, 110, 44);
    press(
        &mut app,
        KeyCode::Char('g'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    assert!(app.editor.commit_graph_view);
    assert_eq!(app.focus, Pane::Editor);

    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(app.commit_filter.is_some(), "f 打开 Filter Branches");
    assert!(app.commit_settings.is_none());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_filter.is_none());

    press(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    assert!(app.commit_settings.is_some(), "s 打开 COMMITS Settings");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_settings.is_none());

    press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    assert!(app.commit_find.is_some(), "/ 打开 Find Commit");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_find.is_none());

    press(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    assert!(
        app.commit_find.is_some(),
        "Ctrl+F 在 COMMITS 视图打开 Find Commit 而不是编辑器查找"
    );
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.commit_find.is_none());

    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    press(&mut app, KeyCode::Char('r'), KeyModifiers::NONE);
    assert_eq!(app.status, "Refreshed Source Control");
    assert!(
        app.graph_fetch.is_some() || app.graph_refetch_queued,
        "r 触发提交图刷新"
    );
    app.graph_fetch = None;
    app.graph_refetch_queued = false;

    // Tab / BackTab 在编辑器 COMMITS 内不改变侧栏停止点也不离开焦点。
    app.source_control.keys = KeyStop::Message;
    press(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(
        app.source_control.keys,
        KeyStop::Message,
        "Tab 不改侧栏停止点"
    );
    press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(
        app.source_control.keys,
        KeyStop::Message,
        "BackTab 不改侧栏停止点"
    );
    assert_eq!(app.focus, Pane::Editor);
    assert!(app.editor.commit_graph_view);
    assert_eq!(app.editor.lines.concat(), "", "COMMITS 视图不接受文本输入");

    // 方向键导航：Home 选 working tree，Down 选最新提交并同步详情。
    press(&mut app, KeyCode::Home, KeyModifiers::NONE);
    assert!(app.commit_graph.selected_working_tree());
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    let selected = app
        .commit_graph
        .selected_commit()
        .expect("Down 应选中第一条提交");
    assert_eq!(
        app.status,
        format!("Loading commit {}\u{2026}", selected.short_hash)
    );
    assert_eq!(app.editor.lines.concat(), "", "图导航不修改隐藏文本缓冲区");
}

/// Vim 模式下 COMMITS 编辑器标签页保留 `Ctrl+W` 窗口前缀：单按只进入前缀
/// 而不关闭标签，`Ctrl+W h/l` 在分栏间导航；关闭标签用 `Alt+W`。非 Vim
/// 模式 `Ctrl+W` 仍直接关闭标签。
#[test]
fn commit_graph_editor_vim_ctrl_w_window_prefix_and_alt_w_close() {
    let (tmp, mut app) = commit_filter_app();
    app.vim.enabled = true;
    let notes = tmp.path().join("app.txt");
    app.editor.open_pinned(&notes).unwrap();
    app.focus = Pane::Editor;
    draw(&mut app, 110, 44);

    press(
        &mut app,
        KeyCode::Char('g'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    assert!(app.editor.commit_graph_view);
    assert!(
        !app.vim_text_editor_active(),
        "COMMITS 视图不交给 Vim 文本编辑状态机"
    );
    assert!(!app.vim_input_active());
    press(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.vim_pane_window, "Vim 模式 Ctrl+W 进入窗口前缀");
    assert!(app.editor.commit_graph_view, "Ctrl+W 前缀不应关闭标签");
    assert_eq!(app.editor.tab_count(), 2);
    press(&mut app, KeyCode::Char('l'), KeyModifiers::NONE);
    assert!(!app.vim_pane_window, "方向键消费后清除窗口前缀");
    assert!(app.editor.commit_graph_view);

    // 回到文件标签并分栏，再在右组打开 COMMITS。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));
    app.split_editor();
    assert!(app.editor_layout.is_split());
    press(
        &mut app,
        KeyCode::Char('g'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    assert!(app.editor.commit_graph_view, "右分栏打开 COMMITS");

    // Ctrl+W h 切到左分栏文件：COMMITS 变为非活动只读，侧栏恢复。
    press(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.vim_pane_window);
    press(&mut app, KeyCode::Char('h'), KeyModifiers::NONE);
    assert!(!app.vim_pane_window);
    assert!(!app.editor.commit_graph_view, "Ctrl+W h 切到左分栏");
    assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));
    draw(&mut app, 110, 44);
    assert!(
        !app.source_control.commits_hidden,
        "非活动 COMMITS 不隐藏侧栏"
    );

    // Ctrl+W l 切回右分栏 COMMITS。
    press(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    press(&mut app, KeyCode::Char('l'), KeyModifiers::NONE);
    assert!(app.editor.commit_graph_view, "Ctrl+W l 切回右分栏 COMMITS");
    draw(&mut app, 110, 44);
    assert!(app.source_control.commits_hidden);

    // Vim 模式下用 Alt+W 关闭活动标签。
    press(&mut app, KeyCode::Char('w'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view, "Alt+W 关闭 COMMITS 标签");
    assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));
    draw(&mut app, 110, 44);
    assert!(!app.source_control.commits_hidden, "关闭后侧栏恢复 COMMITS");
    assert_eq!(app.commit_graph.open_editor_area.width, 1);
}

/// 分栏两侧共享同一文件时，每 tick 的 `sync_symbol_views()` 会走到
/// `follow_symbol_views()`；没有符号标签消失时不能清理 COMMITS 视图临态，
/// 否则 `Ctrl+W` 窗口前缀在下一个方向键到达前就被清掉，分栏导航失效。
#[test]
fn commit_graph_vim_ctrl_w_prefix_survives_shared_split_sync() {
    let (tmp, mut app) = commit_filter_app();
    app.vim.enabled = true;
    let notes = tmp.path().join("app.txt");
    app.editor.open_pinned(&notes).unwrap();
    app.focus = Pane::Editor;
    draw(&mut app, 110, 44);

    press(
        &mut app,
        KeyCode::Char('g'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    assert!(app.editor.commit_graph_view);
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));

    // 在 notes.txt 上垂直分栏：左右两侧共享同一文档，右组先获得焦点。
    app.split_editor();
    assert!(app.editor_layout.is_split());
    assert!(!app.editor.commit_graph_view);
    // Ctrl+W h 切到左组（活动标签仍是 notes.txt），Alt+J 切到同组 COMMITS。
    press(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    press(&mut app, KeyCode::Char('h'), KeyModifiers::NONE);
    assert!(!app.editor.commit_graph_view);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::ALT);
    assert!(app.editor.commit_graph_view, "左分栏应切到 COMMITS 标签");
    draw(&mut app, 110, 44);

    press(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.vim_pane_window, "COMMITS 视图 Ctrl+W 进入窗口前缀");
    // 模拟 tick：共享分栏没有符号标签消失，同步后前缀必须保留。
    let _ = app.sync_symbol_views();
    for _ in 0..3 {
        let _ = app.sync_symbol_views();
        assert!(
            app.vim_pane_window,
            "共享分栏的 tick 同步不应清掉 COMMITS 的 Ctrl+W 窗口前缀"
        );
    }
    // 方向键消费前缀并切到右分栏 notes.txt。
    press(&mut app, KeyCode::Char('l'), KeyModifiers::NONE);
    assert!(!app.vim_pane_window);
    assert!(!app.editor.commit_graph_view, "Ctrl+W l 应切到右分栏 notes.txt");
    assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));
}

/// 活动符号标签因符号消失被 `sync_symbol_views()` 关闭并落回同组 COMMITS
/// 时，会走 `settle_text_editor_transients_for_graph()` 清掉文本标签遗留的
/// 查找栏、补全/参数提示和 Vim Insert，同时保留符号关闭提示。
#[test]
fn commit_graph_clears_transients_when_active_symbol_tab_closes() {
    use crate::vim::VimMode;

    let (tmp, mut app) = commit_filter_app();
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Editor;
    app.focus_pane(Pane::Editor);
    let file = tmp.path().join("two.rs");
    std::fs::write(&file, "fn a() {\n    1\n}\nfn b() {\n    2\n}").unwrap();
    app.editor.open_pinned(&file).unwrap();
    app.editor.cursor_row = 4;
    app.run_command(crate::widgets::command_palette::Command::OpenAsSymbolTab);
    assert!(app.editor.symbol_view.is_some(), "符号标签应已打开");
    app.open_commit_graph_in_editor();
    assert!(app.editor.commit_graph_view);

    // 关掉整文件标签，只留符号标签 + COMMITS，再把活动标签切回符号标签。
    let file_idx = app
        .editor
        .editors
        .iter()
        .position(|e| e.symbol_view.is_none() && e.path.as_deref() == Some(file.as_path()))
        .expect("应存在整文件标签");
    app.editor.close_tab(file_idx);
    let sym_idx = app
        .editor
        .editors
        .iter()
        .position(|e| e.symbol_view.is_some())
        .expect("符号标签仍在");
    assert!(app.activate_editor_tab(sym_idx));
    assert!(app.editor.symbol_view.is_some() && !app.editor.commit_graph_view);

    // 先在符号标签上制造会污染 COMMITS 的临态（都不改 buffer，保持符号
    // 标签 clean，才能被 reload_if_clean 重载并按“符号消失”关闭）：Vim
    // Insert、查找栏、补全与参数提示。
    app.vim.enabled = true;
    press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    assert_eq!(app.vim.mode(), VimMode::Insert);
    app.editor_find = Some(crate::widgets::editor_find::EditorFind::new(
        String::from("stale"),
        crate::search::SearchOpts::default(),
    ));
    app.completion.popup = Some(crate::widgets::completion_popup::CompletionPopup::new(
        vec![crate::lsp::CompletionItem {
            label: String::from("stale-candidate"),
            ..Default::default()
        }],
        String::new(),
        (0, 0),
        file.clone(),
        17,
    ));
    app.completion.request_id = Some(17);
    app.signature_help_popup = Some(
        crate::widgets::signature_help_popup::SignatureHelpPopup::new(
            Vec::new(),
            0,
            (0, 0),
            file.clone(),
            19,
        ),
    );
    app.signature_help_request_id = Some(19);
    app.signature_help_anchor = Some((0, 0, 0));

    // 外部删掉 fn b：无改动的符号标签重载后，sync 判定符号消失并关闭它。
    std::fs::write(&file, "fn a() {\n    1\n}\n").unwrap();
    app.editor
        .reload_if_clean()
        .expect("无改动的符号标签应能重载外部修改")
        .expect("符号标签重载应成功");

    let _ = app.sync_symbol_views();
    assert!(
        app.editor.commit_graph_view,
        "活动符号标签关闭后应落回同组 COMMITS：{}",
        app.status
    );
    assert_editor_transients_cleared_for_commit_graph(&app, "符号标签消失后落回 COMMITS");
    assert!(
        app.status.contains("that symbol is gone"),
        "符号关闭提示应保留在状态栏：{}",
        app.status
    );
    assert!(app.editor.editors.iter().all(|e| e.symbol_view.is_none()));
    assert_eq!(app.editor.tab_count(), 1);
}

/// 活动标签已经是 COMMITS 时，关闭同组非活动符号标签不会改变活动视图，
/// 不能清掉刚按下的 Ctrl+W 窗口前缀（否则 Ctrl+W h/j/k/l 仍会失效）。
#[test]
fn commit_graph_ctrl_w_prefix_survives_closing_other_symbol_tab() {
    let (tmp, mut app) = commit_filter_app();
    app.graph_fetch = None;
    app.graph_refetch_queued = false;
    app.focus = Pane::Editor;
    app.focus_pane(Pane::Editor);
    let file = tmp.path().join("two.rs");
    std::fs::write(&file, "fn a() {\n    1\n}\nfn b() {\n    2\n}").unwrap();
    app.editor.open_pinned(&file).unwrap();
    app.editor.cursor_row = 4;
    app.run_command(crate::widgets::command_palette::Command::OpenAsSymbolTab);
    assert!(app.editor.symbol_view.is_some(), "符号标签应已打开");
    app.open_commit_graph_in_editor();
    assert!(app.editor.commit_graph_view);
    let tabs_before = app.editor.tab_count();
    // 先做一次镜像同步，给两个整文件/符号视图都记下当前 mirror_seq。
    let _ = app.sync_symbol_views();
    assert_eq!(app.editor.tab_count(), tabs_before, "同步不应误关符号标签");

    // 模拟非活动符号标签的文本在磁盘/兄弟视图变化中丢掉了 fn b：改动它的
    // 文本与 edit_seq（作为镜像源），mirror 会把它视为已变化的那份并判定
    // 符号消失。真实按键删除会在按键返回前自动 sync，无法构造“活动仍是
    // COMMITS 时才关闭非活动符号标签”的时机。
    let sym_idx = app
        .editor
        .editors
        .iter()
        .position(|e| e.symbol_view.is_some())
        .expect("符号标签应在同组非活动保留");
    let sym = &mut app.editor.editors[sym_idx];
    sym.lines = vec![String::from("fn a() {"), String::from("    1"), String::from("}")];
    sym.edit_seq += 1;
    sym.dirty = true;

    app.vim.enabled = true;
    press(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.vim_pane_window, "COMMITS 视图 Ctrl+W 应进入窗口前缀");

    let _ = app.sync_symbol_views();
    assert!(
        app.editor.tab_count() < tabs_before,
        "消失的非活动符号标签应被关闭"
    );
    assert!(
        app.editor.editors.iter().all(|e| e.symbol_view.is_none()),
        "符号标签应已关闭"
    );
    assert!(app.editor.commit_graph_view, "活动标签仍应是 COMMITS");
    assert!(
        app.vim_pane_window,
        "关闭非活动符号标签不应清掉 COMMITS 的 Ctrl+W 窗口前缀"
    );
    assert!(
        app.status.contains("that symbol is gone"),
        "符号关闭提示应保留在状态栏：{}",
        app.status
    );
    // 方向键消费前缀，恢复干净状态。
    press(&mut app, KeyCode::Char('l'), KeyModifiers::NONE);
    assert!(!app.vim_pane_window);
}

/// 给文本标签制造会污染 COMMITS 视图的编辑器临态：片段会话、补全弹层、
/// 参数提示与待响应请求。调用方负责再打开内联查找栏并切到 Vim Insert。
fn seed_editor_transients_for_commit_graph(app: &mut App, path: &Path) {
    app.expand_snippet("${1:one}", 0);
    assert!(
        app.editor.snippet_active(),
        "setup: 片段会话应处于活动状态"
    );
    app.completion.popup = Some(crate::widgets::completion_popup::CompletionPopup::new(
        vec![crate::lsp::CompletionItem {
            label: String::from("stale-candidate"),
            ..Default::default()
        }],
        String::new(),
        (0, 0),
        path.to_path_buf(),
        17,
    ));
    app.completion.request_id = Some(17);
    app.signature_help_popup = Some(
        crate::widgets::signature_help_popup::SignatureHelpPopup::new(
            Vec::new(),
            0,
            (0, 0),
            path.to_path_buf(),
            19,
        ),
    );
    app.signature_help_request_id = Some(19);
    app.signature_help_anchor = Some((0, 0, 0));
}

/// 断言切到 COMMITS 后文本标签的查找栏、补全、参数提示、片段和 Vim 临态
/// 都已清掉，不会覆盖提交图或吞掉图的按键。
fn assert_editor_transients_cleared_for_commit_graph(app: &App, when: &str) {
    assert!(app.editor_find.is_none(), "{when}：编辑查找栏应已关闭");
    assert!(
        app.completion.popup.is_none(),
        "{when}：补全弹层应已关闭"
    );
    assert!(
        app.completion.request_id.is_none(),
        "{when}：补全请求应已丢弃"
    );
    assert!(
        app.signature_help_popup.is_none(),
        "{when}：参数提示应已关闭"
    );
    assert!(
        app.signature_help_request_id.is_none(),
        "{when}：参数提示请求应已丢弃"
    );
    assert!(
        app.signature_help_anchor.is_none(),
        "{when}：参数提示锚点应已清除"
    );
    assert!(
        !app.editor.snippet_active(),
        "{when}：片段会话应已结束"
    );
    assert!(
        app.vim_substitute_confirm.is_none(),
        "{when}：`:s///c` 交互确认应已中止"
    );
    assert!(
        !app.vim_block_insert,
        "{when}：Visual Block 插入状态应已结束"
    );
    assert_eq!(
        app.vim.mode(),
        crate::vim::VimMode::Normal,
        "{when}：Vim 应回到 Normal"
    );
}

/// 打开或切换到已有 COMMITS 标签时清掉文本标签遗留的内联查找栏、补全弹层、
/// 参数提示、片段会话和 Vim Insert 临态；COMMITS 视图跳过文本查找栏渲染，
/// 按键优先交给提交图（包括 `f` 与 `Ctrl+F`）。
#[test]
fn commit_graph_open_and_tab_switch_clear_editor_find_popups_snippet_and_vim_mode() {
    use crate::vim::VimMode;

    let (tmp, mut app) = commit_filter_app();
    app.vim.enabled = true;
    let notes = tmp.path().join("app.txt");
    app.editor.open_pinned(&notes).unwrap();
    app.focus = Pane::Editor;
    app.focus_pane(Pane::Editor);

    // 1) 文本标签同时有 Vim Insert + 内联查找栏 + 补全/参数提示/片段：
    //    Ctrl+Alt+G 打开 COMMITS 后全部清理。
    press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    assert_eq!(app.vim.mode(), VimMode::Insert);
    press(&mut app, KeyCode::Char('f'), KeyModifiers::SUPER);
    assert!(
        app.editor_find.is_some(),
        "Vim Insert 下 Cmd+F 应打开内联查找栏"
    );
    assert_eq!(
        app.vim.mode(),
        VimMode::Insert,
        "打开查找栏不应改变 Vim 模式"
    );
    seed_editor_transients_for_commit_graph(&mut app, &notes);
    press(
        &mut app,
        KeyCode::Char('g'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    assert!(app.editor.commit_graph_view, "Ctrl+Alt+G 打开 COMMITS");
    assert_editor_transients_cleared_for_commit_graph(&app, "打开 COMMITS");
    assert_eq!(app.focus, Pane::Editor);
    assert_eq!(app.editor.tab_count(), 2);

    // COMMITS 按键优先：f 打开 Filter Branches；Ctrl+F 打开 Find Commit，
    // 而不是残留的文本查找栏。
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(app.commit_filter.is_some(), "f 应打开 Filter Branches");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    assert!(app.commit_find.is_some(), "Ctrl+F 应打开 Find Commit");
    assert!(app.editor_find.is_none());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // 2) Alt+K 回 notes 后重新制造临态（不开查找栏），按 Alt+J 切到已有
    //    COMMITS：切换路径同样清理 Vim 临态、补全/参数提示/片段。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view, "Alt+K 切回 notes");
    assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));
    press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    assert_eq!(app.vim.mode(), VimMode::Insert);
    seed_editor_transients_for_commit_graph(&mut app, &notes);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::ALT);
    assert!(app.editor.commit_graph_view, "Alt+J 切到已有 COMMITS 标签");
    assert_editor_transients_cleared_for_commit_graph(&app, "Alt+J 切到 COMMITS");
    assert_eq!(app.editor.tab_count(), 2, "Alt+J 复用已有标签而不是新建");

    // 3) 查找栏打开时实际按 Alt+J / Alt+K 仍切换标签（查找栏不能把带
    //    Alt 的标签快捷键当成查询字符吞掉）：切到已有 COMMITS 时同样清理
    //    editor_find 与其余临态，查询字符也不写进文本缓冲。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    assert_eq!(app.vim.mode(), VimMode::Insert);
    press(&mut app, KeyCode::Char('f'), KeyModifiers::SUPER);
    assert!(app.editor_find.is_some());
    seed_editor_transients_for_commit_graph(&mut app, &notes);
    let before_lines = app.editor.lines.clone();
    // 查询字符进入查找栏，不落到文本缓冲。
    press(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::ALT);
    assert!(
        app.editor.commit_graph_view,
        "查找栏打开时 Alt+J 应切到已有 COMMITS 标签"
    );
    assert_editor_transients_cleared_for_commit_graph(&app, "查找栏中 Alt+J 切到 COMMITS");
    assert_eq!(app.editor.tab_count(), 2, "Alt+J 复用已有标签而不是新建");
    // Alt+K 切回文本标签：查找栏不会重现，查询字符也没有写进缓冲。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    assert!(app.editor_find.is_none(), "切回文本标签后查找栏不残留");
    assert_eq!(app.editor.lines, before_lines, "查找栏查询字符不应写进缓冲");
    press(&mut app, KeyCode::Char('j'), KeyModifiers::ALT);
    assert!(app.editor.commit_graph_view, "Alt+J 回 COMMITS 供后续步骤继续");

    // 直接走 switch_editor_tab（鼠标点标签、completion 打开标签等其它
    // 调用方共用）切换同样清理临态。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('f'), KeyModifiers::SUPER);
    assert!(app.editor_find.is_some());
    seed_editor_transients_for_commit_graph(&mut app, &notes);
    app.switch_editor_tab(true);
    assert!(app.editor.commit_graph_view);
    assert_editor_transients_cleared_for_commit_graph(&app, "switch_editor_tab 切到 COMMITS");
    assert_eq!(app.editor.tab_count(), 2);

    // 4) 复用打开路径（open_commit_graph_in_editor）清掉查找栏与其余临态。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('f'), KeyModifiers::SUPER);
    assert!(app.editor_find.is_some());
    seed_editor_transients_for_commit_graph(&mut app, &notes);
    app.open_commit_graph_in_editor();
    assert!(app.editor.commit_graph_view);
    assert_editor_transients_cleared_for_commit_graph(&app, "复用打开 COMMITS");
    assert_eq!(app.editor.tab_count(), 2, "复用打开已有 COMMITS 标签");

    // 5) 兜底：哪怕 editor_find 仍意外存在，COMMITS 视图不绘制文本查找栏，
    //    且按键优先交给提交图。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    app.editor_find = Some(crate::widgets::editor_find::EditorFind::new(
        String::new(),
        crate::search::SearchOpts::default(),
    ));
    app.editor.open_commit_graph();
    app.focus_pane(Pane::Editor);
    let screen = draw_screen(&mut app, 110, 44);
    assert!(
        !screen.contains(" Find ") && !screen.contains("Find: type to search"),
        "COMMITS 视图不应绘制文本查找栏：\n{screen}"
    );
    press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(
        app.commit_filter.is_some(),
        "残留 editor_find 不应吞掉 COMMITS 的 f 键"
    );
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
}

/// 编辑器 COMMITS 标签页里的提交比较：Ctrl+点击另一行进入比较（不能被
/// 文本编辑器的 Go to Definition 分支吞掉），右键 Select for Compare /
/// Compare with Selected 同样进入比较并更新侧栏 COMMIT/CHANGES；选中行保持
/// 不变，不打开新的 diff 标签。
#[test]
fn commit_graph_editor_ctrl_click_and_right_click_compare_update_detail() {
    use crate::widgets::source_control::CommitDetailMode;

    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    app.vim.enabled = false;
    let notes = p.join("f.txt");
    app.editor.open_pinned(&notes).unwrap();
    app.focus = Pane::Editor;
    app.open_commit_graph_in_editor();
    assert!(app.editor.commit_graph_view, "在编辑器标签页打开 COMMITS");
    assert_eq!(app.focus, Pane::Editor);
    draw(&mut app, 110, 44);
    assert!(app.source_control.commits_hidden, "编辑器显示时侧栏隐藏 COMMITS");

    let first = commit_row_at(&mut app, "first commit").1;
    let second = commit_row_at(&mut app, "second commit").1;
    let third = commit_row_at(&mut app, "third commit").1;
    let tabs = app.editor.tab_count();

    // 普通点击 first：进入单 commit 详情。
    click_commit_row(&mut app, "first commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the first commit detail in editor COMMITS");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(first.hash.as_str())
    );
    assert!(matches!(
        app.source_control.detail.as_ref().map(|d| &d.mode),
        Some(CommitDetailMode::Single { hash, .. }) if hash == &first.hash
    ));

    // Ctrl+点击 third：必须进入 first..third 比较，而不是被文本编辑器的
    // Go to Definition 分支吞掉；选中行保持 first，侧栏详情更新。
    click_commit_row(&mut app, "third commit", KeyModifiers::CONTROL);
    assert_eq!(
        app.status,
        format!(
            "Loading git diff {}..{}\u{2026}",
            first.short_hash, third.short_hash
        ),
        "Ctrl+点击应发起第一次..第三次比较"
    );
    finish_git_view(&mut app, "the editor ctrl-click compare detail");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(first.hash.as_str()),
        "Ctrl+点击比较不移动选中行"
    );
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(first.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_peer().map(|c| c.hash.as_str()),
        Some(third.hash.as_str())
    );
    let detail = app.source_control.detail.as_ref().expect("进入比较详情");
    assert!(matches!(
        &detail.mode,
        CommitDetailMode::Compare { left, right, .. }
            if left == &first.hash && right == &third.hash
    ));
    assert_eq!(
        detail
            .messages
            .iter()
            .map(|m| m.short.as_str())
            .collect::<Vec<_>>(),
        vec![first.short_hash.as_str(), third.short_hash.as_str()]
    );
    assert!(
        detail.entries.iter().any(|e| e.path == "f.txt"),
        "比较详情 CHANGES 应列出 f.txt：{:?}",
        detail.entries.iter().map(|e| &e.path).collect::<Vec<_>>()
    );
    assert_eq!(
        app.status,
        format!("Showing changes {}..{}", first.short_hash, third.short_hash)
    );
    assert_eq!(app.editor.tab_count(), tabs, "比较不新开 diff 标签");
    assert!(app.editor.commit_graph_view);

    // 右键 second -> Select for Compare，再右键 third -> Compare with
    // Selected (second)：右键比较路径同样更新侧栏详情。
    click_commit_row(&mut app, "second commit", KeyModifiers::NONE);
    finish_git_view(&mut app, "the second commit detail in editor COMMITS");
    assert!(app.editor.commit_graph_view);

    right_click_commit(&mut app, "second commit");
    pick_commit_menu(&mut app, None, "Select for Compare");
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(
        app.status,
        format!("Selected {} for compare", second.short_hash)
    );
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.hash.as_str()),
        "Select for Compare 不移动选中行"
    );

    let cs_label = format!("Compare with Selected ({})", second.short_hash);
    right_click_commit(&mut app, "third commit");
    pick_commit_menu(&mut app, None, &cs_label);
    assert_eq!(
        app.status,
        format!(
            "Loading git diff {}..{}\u{2026}",
            second.short_hash, third.short_hash
        ),
        "右键 Compare with Selected 应发起 second..third 比较"
    );
    finish_git_view(&mut app, "the editor right-click compare detail");
    assert_eq!(
        app.commit_graph.selected_commit().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_anchor().map(|c| c.hash.as_str()),
        Some(second.hash.as_str())
    );
    assert_eq!(
        app.commit_graph.compare_peer().map(|c| c.hash.as_str()),
        Some(third.hash.as_str())
    );
    let detail = app.source_control.detail.as_ref().expect("右键比较进入详情");
    assert!(matches!(
        &detail.mode,
        CommitDetailMode::Compare { left, right, .. }
            if left == &second.hash && right == &third.hash
    ));
    assert_eq!(
        detail
            .messages
            .iter()
            .map(|m| m.short.as_str())
            .collect::<Vec<_>>(),
        vec![second.short_hash.as_str(), third.short_hash.as_str()]
    );
    assert!(detail.entries.iter().any(|e| e.path == "f.txt"));
    assert_eq!(
        app.status,
        format!("Showing changes {}..{}", second.short_hash, third.short_hash)
    );
    draw(&mut app, 110, 44);
    assert!(app.editor.commit_graph_view);
    assert!(app.source_control.commits_hidden);
}

/// 编辑器 COMMITS 里 Ctrl+Shift+点击仍是导航后退（nav_back，文档中的
/// 编辑器 Go Back 鼠标手势），不能被无 Shift 的 Ctrl+点击比较分支吞掉。
#[test]
fn commit_graph_editor_ctrl_shift_click_goes_back() {
    let tmp = commit_compare_repo();
    let p = tmp.path();
    let mut app = commit_graph_app(p);
    app.vim.enabled = false;
    let notes = p.join("f.txt");
    app.editor.open_pinned(&notes).unwrap();
    app.focus = Pane::Editor;
    app.focus_pane(Pane::Editor);
    // 打开 COMMITS 前在文本标签记录一个导航位置（真实按键路径由
    // recording_file_switches 记录等价的一条）。
    app.nav.record(NavLoc {
        path: notes.clone(),
        row: 0,
        col: 0,
    });
    app.open_commit_graph_in_editor();
    assert!(app.editor.commit_graph_view);
    assert_eq!(app.editor.tab_count(), 2);

    click_commit_row(
        &mut app,
        "first commit",
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert!(
        !app.editor.commit_graph_view,
        "Ctrl+Shift+点击应 Go Back 回到 notes.txt，而不是留在 COMMITS"
    );
    assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));
    assert!(
        app.status.starts_with("Back to ") && app.status.contains("f.txt line 1"),
        "Go Back 状态提示不符：{}",
        app.status
    );
    assert_eq!(app.editor.tab_count(), 2, "Go Back 不应关闭 COMMITS 标签");
    assert!(
        app.commit_graph.compare_anchor().is_none(),
        "Ctrl+Shift+点击不应设为比较基准"
    );
}

/// 构造 [notes.txt, COMMITS] 两个标签、当前活动 notes.txt，并制造文本标签
/// 遗留的 Vim Insert、内联查找栏、补全/参数提示与片段会话，供关闭标签
/// 清理测试使用。
fn notes_commits_tabs_with_transients() -> (tempfile::TempDir, App, PathBuf) {
    let (tmp, mut app) = commit_filter_app();
    app.vim.enabled = true;
    let notes = tmp.path().join("app.txt");
    app.editor.open_pinned(&notes).unwrap();
    app.focus = Pane::Editor;
    app.focus_pane(Pane::Editor);
    app.open_commit_graph_in_editor();
    assert!(app.editor.commit_graph_view);
    assert_eq!(app.editor.tab_count(), 2, "setup: notes.txt 与 COMMITS");
    // Alt+K 切回 notes.txt，COMMITS 保留为另一个标签。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));
    press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    assert_eq!(app.vim.mode(), crate::vim::VimMode::Insert);
    assert!(
        app.editor_find.is_none(),
        "setup: 切回 notes.txt 后查找栏不应还开着"
    );
    press(&mut app, KeyCode::Char('f'), KeyModifiers::SUPER);
    assert!(app.editor_find.is_some(), "setup: 查找栏已打开");
    seed_editor_transients_for_commit_graph(&mut app, &notes);
    // Close Saved / Close Others 等批量关闭入口跳过 dirty 标签；这里只验证
    // 临态清理，把片段展开造成的修改标记为已保存，确保 notes.txt 会被关闭。
    app.editor.dirty = false;
    (tmp, app, notes)
}

/// 断言 COMMITS 成为活动标签后文本临态已清理，并直接响应图按键。
fn assert_graph_revealed_and_clean(app: &mut App, when: &str) {
    assert!(app.editor.commit_graph_view, "{when}: COMMITS 应成为活动标签");
    assert_editor_transients_cleared_for_commit_graph(app, when);
    press(app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(
        app.commit_filter.is_some(),
        "{when}: COMMITS 的 f 应打开 Filter Branches"
    );
    press(app, KeyCode::Esc, KeyModifiers::NONE);
}

/// 关闭文本标签使 COMMITS 成为活动标签的所有入口（单标签关闭、Close
/// Others、Close to the Right、Close All、Close Saved）都要清理文本标签
/// 遗留的查找栏、补全/参数提示、片段与 Vim Insert 状态；活动标签仍是文本
/// 时关闭其他标签则不能误清查找栏。
#[test]
fn closing_tabs_that_reveal_commit_graph_clears_text_transients() {
    // 1) close_tab_now：Alt+W / 关闭按钮 / 标签菜单 Close 的共用完成路径。
    let (_tmp, mut app, _notes) = notes_commits_tabs_with_transients();
    assert_eq!(app.editor.active_index(), 0);
    app.close_tab_now(0);
    assert_graph_revealed_and_clean(&mut app, "close_tab_now 关闭文本标签");

    // 2) Close Others 保留 COMMITS。
    let (_tmp, mut app, _notes) = notes_commits_tabs_with_transients();
    let commits_idx = app
        .editor
        .editors
        .iter()
        .position(|e| e.commit_graph_view)
        .expect("COMMITS 标签");
    app.close_other_tabs(commits_idx);
    assert_graph_revealed_and_clean(&mut app, "close_other_tabs 保留 COMMITS");

    // 3) Close to the Right：COMMITS 在左、活动 notes.txt 在右，关闭右侧
    //    文本标签后活动落到 COMMITS。
    let (_tmp, mut app, _notes) = notes_commits_tabs_with_transients();
    assert_eq!(app.editor.move_tab(1, 0), Some(0), "把 COMMITS 移到最左");
    assert!(!app.editor.commit_graph_view, "notes.txt 仍是活动标签");
    app.close_tabs_to_right(0);
    assert_graph_revealed_and_clean(&mut app, "close_tabs_to_right 保留 COMMITS");

    // 4) Close All：固定 COMMITS 后全量关闭干净文本标签，COMMITS 存活并
    //    成为活动标签。
    let (_tmp, mut app, _notes) = notes_commits_tabs_with_transients();
    let commits_idx = app
        .editor
        .editors
        .iter()
        .position(|e| e.commit_graph_view)
        .expect("COMMITS 标签");
    app.toggle_tab_pin(commits_idx);
    assert!(app.editor.is_pinned(0), "固定的 COMMITS 应排在最左");
    assert!(!app.editor.commit_graph_view, "notes.txt 仍是活动标签");
    app.close_all_tabs();
    assert_graph_revealed_and_clean(&mut app, "close_all_tabs 保留固定 COMMITS");

    // 5) Close Saved：固定 COMMITS 后关闭已保存的 notes.txt，活动落到
    //    COMMITS。
    let (_tmp, mut app, _notes) = notes_commits_tabs_with_transients();
    let commits_idx = app
        .editor
        .editors
        .iter()
        .position(|e| e.commit_graph_view)
        .expect("COMMITS 标签");
    app.toggle_tab_pin(commits_idx);
    assert!(!app.editor.commit_graph_view);
    app.close_saved_tabs();
    assert_graph_revealed_and_clean(&mut app, "close_saved_tabs 保留固定 COMMITS");

    // 6) 活动标签仍是文本时关闭其他标签（COMMITS 被关掉）不应清掉文本
    //    查找栏：settle 只在 COMMITS 成为活动标签时生效。
    let (_tmp, mut app, _notes) = notes_commits_tabs_with_transients();
    app.close_other_tabs(0);
    assert!(!app.editor.commit_graph_view, "保留的 notes.txt 仍活动");
    assert!(app.editor_find.is_some(), "文本查找栏不应被误清");
    assert_eq!(app.editor.tab_count(), 1);

    // 7) 固定的 notes.txt 让 Close Others 提前走到 removed == 0 返回，但
    //    close_others 已将 active 切到 COMMITS：提前返回前也必须清理文本
    //    临态并同步状态，notes.txt 仍保留。
    let (_tmp, mut app, notes) = pinned_notes_commits_for_close_others("one\ntwo\n");
    press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    assert_eq!(app.vim.mode(), crate::vim::VimMode::Insert);
    press(&mut app, KeyCode::Char('f'), KeyModifiers::SUPER);
    assert!(app.editor_find.is_some());
    seed_editor_transients_for_commit_graph(&mut app, &notes);
    app.editor.dirty = false;
    let commits_idx = app
        .editor
        .editors
        .iter()
        .position(|e| e.commit_graph_view)
        .expect("COMMITS 标签");
    app.close_other_tabs(commits_idx);
    assert_eq!(
        app.editor.tab_count(),
        2,
        "固定的 notes.txt 与 COMMITS 都应保留"
    );
    assert!(app.editor.is_pinned(0), "notes.txt 仍固定");
    assert_eq!(app.status, "No other tabs to close");
    assert_graph_revealed_and_clean(&mut app, "固定 notes 时 Close Others 提前返回");
}

/// 固定 notes.txt 后 `close_other_tabs(COMMITS)` 不关闭任何标签也会把活动
/// 页切到 COMMITS（提前返回路径）；返回 app 与 notes 路径。
fn pinned_notes_commits_for_close_others(
    content: &str,
) -> (tempfile::TempDir, App, PathBuf) {
    let (tmp, mut app) = commit_filter_app();
    app.vim.enabled = true;
    let notes = tmp.path().join("pinned-notes.txt");
    std::fs::write(&notes, content).unwrap();
    app.editor.open_pinned(&notes).unwrap();
    app.focus = Pane::Editor;
    app.focus_pane(Pane::Editor);
    app.open_commit_graph_in_editor();
    assert!(app.editor.commit_graph_view);
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));
    app.toggle_tab_pin(0);
    assert!(app.editor.is_pinned(0));
    assert!(
        !app.editor.commit_graph_view,
        "固定后 notes.txt 仍是活动标签"
    );
    (tmp, app, notes)
}

/// `:s///c` 交互确认或 Visual Block 多光标 Insert 中关闭标签使 COMMITS 成为
/// 活动页：与 Vim mode 无关的临态（确认、块插入、多光标记录）也要清掉，
/// 旧确认不能吞键或把替换应用到 COMMITS，切回文本后正文未变且为 Normal。
#[test]
fn closing_tabs_revealing_commit_graph_clears_vim_confirm_and_block_insert() {
    use crate::vim::VimMode;

    // 1) `:s///c` 交互确认：Vim 此时已是 Normal，仍须清除确认状态。
    let (_tmp, mut app, _notes) = pinned_notes_commits_for_close_others("foo foo\n");
    app.vim_run_ex("%s/foo/bar/gc");
    assert!(
        app.vim_substitute_confirm.is_some(),
        "setup: `:s///c` 进入交互确认"
    );
    assert_eq!(app.status, "replace with bar (y/n/a/q/l)");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    let commits_idx = app
        .editor
        .editors
        .iter()
        .position(|e| e.commit_graph_view)
        .expect("COMMITS 标签");
    app.close_other_tabs(commits_idx);
    assert!(
        app.editor.commit_graph_view,
        "固定 notes 时 Close Others 切到 COMMITS"
    );
    assert!(
        app.vim_substitute_confirm.is_none(),
        "切到 COMMITS 后 `:s///c` 确认必须清除"
    );
    assert_graph_revealed_and_clean(&mut app, "`:s///c` 确认中关闭标签");
    // 旧的 y 回答不能继续确认，也不能改动 COMMITS 编辑缓冲。
    let graph_lines = app.editor.lines.clone();
    press(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(app.editor.commit_graph_view);
    assert!(app.vim_substitute_confirm.is_none());
    assert_eq!(app.editor.lines, graph_lines, "y 不应改动 COMMITS 缓冲");
    // 切回保留的 notes.txt：替换未应用，确认不重现，Vim 为 Normal。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    assert_eq!(app.editor.lines, vec!["foo foo"]);
    assert!(app.vim_substitute_confirm.is_none());
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // 2) Visual Block `I` 多光标 Insert（vim_block_insert）：关闭标签后
    //    退出 Insert、清块插入标记，旧文本标签的多光标经既有归一路径折叠。
    let (_tmp, mut app, _notes) = pinned_notes_commits_for_close_others("abcd\n1234\n");
    press(&mut app, KeyCode::Char('v'), KeyModifiers::CONTROL);
    assert_eq!(app.vim.mode(), VimMode::VisualBlock);
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('I'), KeyModifiers::NONE);
    assert_eq!(app.vim.mode(), VimMode::Insert);
    assert!(app.vim_block_insert, "setup: Visual Block I 进入多光标插入");
    assert!(app.editor.has_multi_cursor(), "setup: 存在多个块插入光标");
    let commits_idx = app
        .editor
        .editors
        .iter()
        .position(|e| e.commit_graph_view)
        .expect("COMMITS 标签");
    app.close_other_tabs(commits_idx);
    assert!(app.editor.commit_graph_view);
    assert!(
        !app.vim_block_insert,
        "切到 COMMITS 后 Visual Block 插入标记必须清除"
    );
    assert_graph_revealed_and_clean(&mut app, "Visual Block INSERT 中关闭标签");
    // 切回保留的 notes.txt：Normal，块插入所属标签的多光标立即经
    // `vim_block_dirty` 折叠；随后输入 `iZ` 只改首行，不能写到第二行。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(!app.vim_block_insert);
    assert!(
        !app.editor.has_multi_cursor(),
        "切回 notes.txt 时应立即折叠旧块多光标"
    );
    assert!(app.editor.selection.is_none());
    press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    assert_eq!(app.vim.mode(), VimMode::Insert);
    press(&mut app, KeyCode::Char('Z'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(
        app.editor.lines,
        vec!["Zabcd", "1234"],
        "切回后的 Insert 必须是单光标，不能同时改第二行"
    );
    assert_eq!(app.vim.mode(), VimMode::Normal);
    press(&mut app, KeyCode::Char('u'), KeyModifiers::NONE);
    assert_eq!(app.editor.lines, vec!["abcd", "1234"]);
}

/// 切到 COMMITS/diff 只清理块/块插入所属标签的 Vim 多光标，不能无条件清掉
/// 后台文本标签里用户有意保留的普通选区/多光标（如 Vim Normal 下的鼠标选区
/// 或 Alt+点击多光标）。
#[test]
fn switching_to_commit_graph_preserves_plain_background_selection_and_carets() {
    use crate::widgets::editor::EditorSelection;

    let (_tmp, mut app, _notes) = pinned_notes_commits_for_close_others("abcd\n1234\n");
    let selection = EditorSelection {
        anchor: (0, 0),
        head: (0, 2),
    };
    app.editor.selection = Some(selection);
    app.editor.carets = vec![EditorSelection::new(1, 0)];
    assert!(app.editor.has_multi_cursor(), "setup: notes 有普通多光标");
    assert!(!app.vim_block_insert);
    assert_eq!(app.vim.mode(), crate::vim::VimMode::Normal);

    press(&mut app, KeyCode::Char('j'), KeyModifiers::ALT);
    assert!(app.editor.commit_graph_view, "Alt+J 应在固定 notes 后切到 COMMITS");
    let notes_editor = app
        .editor
        .editors
        .iter()
        .find(|ed| !ed.commit_graph_view)
        .expect("后台 notes 标签");
    assert_eq!(
        notes_editor.selection,
        Some(selection),
        "切到 COMMITS 不应清掉后台文本标签的普通选区"
    );
    assert!(
        notes_editor.has_multi_cursor(),
        "切到 COMMITS 不应清掉后台文本标签的普通多光标"
    );

    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    assert_eq!(app.editor.selection, Some(selection));
    assert!(app.editor.has_multi_cursor());
}

/// 分屏焦点切换（Focus Group / Ctrl+W w / Ctrl+W h/j/k/l 共用
/// `refocus_editor_group`）：左分屏 notes.txt 处于 Visual Block 多光标
/// INSERT 时切到右分屏 COMMITS，必须退出 INSERT、结束撤销组并清掉旧分屏
/// 的块多光标；切回左分屏后 `iZ` 只能单光标修改首行。
#[test]
fn split_focus_switch_clears_visual_block_insert_on_old_group() {
    use crate::app::editor_layout::{Dir, SplitDir};
    use crate::vim::VimMode;

    fn split_with_left_block_insert() -> (tempfile::TempDir, App, PathBuf) {
        let (tmp, mut app, notes) =
            pinned_notes_commits_for_close_others("abcd\n1234\n");
        app.split_editor_dir(SplitDir::Horizontal, true);
        assert!(app.editor_layout.is_split());
        assert_eq!(app.editor_layout.active_dfs_index(), 1, "新分屏在右侧");
        // 右分屏（新组）打开 COMMITS，左分屏保留 notes.txt。
        app.open_commit_graph_in_editor();
        assert!(app.editor.commit_graph_view);
        app.focus_editor_group(true);
        assert_eq!(app.editor_layout.active_dfs_index(), 0);
        assert!(!app.editor.commit_graph_view);
        assert_eq!(app.editor.path.as_deref(), Some(notes.as_path()));
        press(&mut app, KeyCode::Char('v'), KeyModifiers::CONTROL);
        assert_eq!(app.vim.mode(), VimMode::VisualBlock);
        press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        press(&mut app, KeyCode::Char('I'), KeyModifiers::NONE);
        assert_eq!(app.vim.mode(), VimMode::Insert);
        assert!(app.vim_block_insert);
        assert!(app.editor.has_multi_cursor());
        assert!(app.editor.undo_group_open());
        (tmp, app, notes)
    }

    let switches: [(&str, fn(&mut App)); 3] = [
        ("focus_editor_group", |app| app.focus_editor_group(false)),
        ("vim_cycle_group", |app| app.vim_cycle_group(true)),
        ("vim_focus_group_dir", |app| {
            app.vim_focus_group_dir(Dir::Right);
        }),
    ];
    for (name, switch) in switches {
        let (_tmp, mut app, notes) = split_with_left_block_insert();
        switch(&mut app);
        assert_eq!(
            app.editor_layout.active_dfs_index(),
            1,
            "{name}: 应聚焦右分屏 COMMITS"
        );
        assert!(app.editor.commit_graph_view, "{name}: 右分屏 COMMITS 活动");
        assert_eq!(app.vim.mode(), VimMode::Normal, "{name}: 离开块插入回到 Normal");
        assert!(!app.vim_block_insert, "{name}: 块插入标记应清除");
        assert!(
            app.editor.editors.iter().all(|ed| !ed.undo_group_open()),
            "{name}: 所有标签的 Vim 撤销组应结束"
        );
        let left = app
            .editor_layout
            .inactive_groups()
            .next()
            .expect("{name}: 左分屏仍在");
        let left_notes = left
            .editors
            .iter()
            .find(|ed| ed.path.as_deref() == Some(notes.as_path()))
            .expect("{name}: 左分屏 notes.txt 仍保留");
        assert!(
            !left_notes.has_multi_cursor(),
            "{name}: 旧分屏 notes.txt 的块插入多光标应清除"
        );
        assert!(left_notes.selection.is_none());

        // 切回左分屏 notes.txt：Normal、单光标，`iZ` 只改首行。
        app.focus_editor_group(true);
        assert_eq!(app.editor_layout.active_dfs_index(), 0);
        assert!(!app.editor.commit_graph_view);
        assert_eq!(app.vim.mode(), VimMode::Normal);
        assert!(!app.editor.has_multi_cursor());
        press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
        assert_eq!(app.vim.mode(), VimMode::Insert);
        press(&mut app, KeyCode::Char('Z'), KeyModifiers::NONE);
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(
            app.editor.lines,
            vec!["Zabcd", "1234"],
            "{name}: 切回后的 Insert 必须是单光标，不能同时改第二行"
        );
        press(&mut app, KeyCode::Char('u'), KeyModifiers::NONE);
        assert_eq!(app.editor.lines, vec!["abcd", "1234"]);
    }
}

/// 固定的 notes.txt 停在 Vim Insert（撤销组打开）时 `Close Others` 使 COMMITS
/// 成为活动页，再切回 notes 后用跳过 Vim 的粘贴修改：切走时必须关闭旧标签的
/// Vim 撤销组，粘贴才能单独成为一个撤销步，不能并入旧的 Insert。
#[test]
fn closing_others_to_commit_graph_ends_vim_insert_undo_group() {
    use crate::vim::VimMode;

    let (_tmp, mut app, _notes) = pinned_notes_commits_for_close_others("one\n");
    press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    assert_eq!(app.vim.mode(), VimMode::Insert);
    assert_eq!(app.editor.lines, vec!["Qone"]);
    assert!(
        app.editor.undo_group_open(),
        "setup: Vim Insert 撤销组处于打开状态"
    );
    let commits_idx = app
        .editor
        .editors
        .iter()
        .position(|e| e.commit_graph_view)
        .expect("COMMITS 标签");
    app.close_other_tabs(commits_idx);
    assert!(app.editor.commit_graph_view);
    assert!(
        !app.editor.editors.iter().any(|ed| ed.undo_group_open()),
        "切到 COMMITS 必须结束所有标签仍打开的 Vim 撤销组"
    );
    assert_graph_revealed_and_clean(&mut app, "Vim Insert 中 Close Others 提前返回");

    // 切回保留的 notes.txt：Vim Normal，内容保留刚输入的 Q。
    press(&mut app, KeyCode::Char('k'), KeyModifiers::ALT);
    assert!(!app.editor.commit_graph_view);
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(app.editor.lines, vec!["Qone"]);
    assert!(!app.editor.undo_group_open());

    // 跳过 Vim 状态机的粘贴是新的一步：第一次 u 只撤销 Y，第二次 u 才撤销 Q。
    app.handle_paste("Y");
    let pasted = app.editor.lines[0].clone();
    assert!(
        pasted == "QYone" || pasted == "YQone",
        "粘贴应插入光标处，实际：{pasted:?}"
    );
    press(&mut app, KeyCode::Char('u'), KeyModifiers::NONE);
    assert_eq!(
        app.editor.lines,
        vec!["Qone"],
        "第一次 u 只撤销粘贴，不能连带撤销旧的 Insert 输入"
    );
    press(&mut app, KeyCode::Char('u'), KeyModifiers::NONE);
    assert_eq!(
        app.editor.lines,
        vec!["one"],
        "第二次 u 撤销旧 Insert 输入的 Q"
    );
    assert_eq!(app.vim.mode(), VimMode::Normal);
}

/// 构造一个真实仓库：4 个有改动的文件，平铺 entries 顺序与 tree 深度优先
/// 显示顺序刻意不同（tree 顺序：docs/guide/intro.md → docs/README.md →
/// src/app/main.rs → root.txt；平铺顺序：root.txt → docs/README.md →
/// src/app/main.rs → docs/guide/intro.md）。每个文件有两个 hunk，供 F2/F3
/// 与跨文件 hunk 导航测试使用。
fn scm_tree_repo_app() -> (tempfile::TempDir, App, String, String) {
    use crate::git::{ChangeEntry, ChangeKind};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git_init_with_identity(root);
    let files = [
        "root.txt",
        "docs/README.md",
        "src/app/main.rs",
        "docs/guide/intro.md",
    ];
    for name in files {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text: String = (1..=12).map(|i| format!("{name} line {i:02}\n")).collect();
        std::fs::write(&path, text).unwrap();
    }
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-q", "-m", "base"]);
    for name in files {
        let mut lines: Vec<String> = (1..=12).map(|i| format!("{name} line {i:02}")).collect();
        lines[1] = format!("{name} EDITED 02");
        lines[9] = format!("{name} EDITED 10");
        let path = root.join(name);
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    }
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-q", "-m", "change all"]);
    let hash = git_ok(root, &["rev-parse", "HEAD"]);
    let short = git_ok(root, &["rev-parse", "--short", "HEAD"]);
    // 工作区再次修改（每个文件两个 hunk），让 CHANGES 非空。
    for name in files {
        let mut lines: Vec<String> = (1..=12).map(|i| format!("{name} line {i:02}")).collect();
        lines[1] = format!("{name} EDITED 02");
        lines[5] = format!("{name} WORK 06");
        lines[9] = format!("{name} EDITED 10");
        let path = root.join(name);
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    }
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.show_tree = true;
    app.set_sidebar_view(SidebarView::SourceControl);
    app.source_control.status.in_repo = true;
    app.source_control.status.branch = Some("main".into());
    app.source_control.entries = vec![
        ChangeEntry {
            path: "root.txt".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "docs/README.md".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "src/app/main.rs".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
        ChangeEntry {
            path: "docs/guide/intro.md".into(),
            kind: ChangeKind::Modified,
            ..Default::default()
        },
    ];
    (tmp, app, hash, short)
}

/// 工作区 tree 模式下 F2/F3 按目录树显示顺序切换文件（不是平铺的 entries
/// 原序）；平铺模式保持原顺序；tree 下列表焦点 `t` 切换显示方式（修饰键
/// 不触发）、Enter/Left/Right 折叠展开目录、折叠隐藏的目录不响应按键，
/// 文件行 Enter 打开 diff。
#[test]
fn source_control_tree_f2_f3_follow_display_order_and_list_keys() {
    use crate::git::ChangeSection;
    use crate::widgets::source_control::ChangesListView;
    let (_tmp, mut app, _hash, _short) = scm_tree_repo_app();
    let rel = |app: &App| -> Option<String> {
        match &app.editor.diff.as_ref()?.source {
            crate::widgets::diff::DiffSource::HeadVsWorking { rel, .. } => Some(rel.clone()),
            _ => None,
        }
    };

    // 平铺：F3 从无选中按 entries 原序 root.txt → docs/README.md →
    // src/app/main.rs → docs/guide/intro.md；F2 反向。
    app.focus = Pane::Editor;
    let flat = [
        (Some(0), "root.txt"),
        (Some(1), "docs/README.md"),
        (Some(2), "src/app/main.rs"),
        (Some(3), "docs/guide/intro.md"),
    ];
    for (idx, path) in flat {
        press(&mut app, KeyCode::F(3), KeyModifiers::NONE);
        assert_eq!(app.source_control.selected_change, idx);
        assert_eq!(rel(&app).as_deref(), Some(path));
    }
    press(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(
        app.source_control.selected_change,
        Some(3),
        "平铺末尾 F3 不回绕"
    );

    // 切到 tree 并清掉选中：F3 按 tree 深度优先顺序 docs/guide/intro.md →
    // docs/README.md → src/app/main.rs → root.txt；F2 反向。
    app.source_control.set_changes_view(ChangesListView::Tree);
    app.source_control.selected_change = None;
    let tree = [
        (Some(3), "docs/guide/intro.md"),
        (Some(1), "docs/README.md"),
        (Some(2), "src/app/main.rs"),
        (Some(0), "root.txt"),
    ];
    for (idx, path) in tree {
        press(&mut app, KeyCode::F(3), KeyModifiers::NONE);
        assert_eq!(app.source_control.selected_change, idx);
        assert_eq!(rel(&app).as_deref(), Some(path), "tree F3 顺序");
        assert_eq!(app.focus, Pane::Editor, "F3 不移动焦点");
    }
    press(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(
        app.source_control.selected_change,
        Some(0),
        "tree 末尾 F3 不回绕"
    );
    for (idx, path) in [
        (Some(2), "src/app/main.rs"),
        (Some(1), "docs/README.md"),
        (Some(3), "docs/guide/intro.md"),
    ] {
        press(&mut app, KeyCode::F(2), KeyModifiers::NONE);
        assert_eq!(app.source_control.selected_change, idx);
        assert_eq!(rel(&app).as_deref(), Some(path), "tree F2 反向顺序");
    }
    press(&mut app, KeyCode::F(2), KeyModifiers::NONE);
    assert_eq!(
        app.source_control.selected_change,
        Some(3),
        "tree 开头 F2 不回绕"
    );

    // 列表焦点 `t` 在平铺 / tree 间切换；Ctrl/Alt + t 不切换
    // （Super+t 在上层由全局终端拆分快捷键接管，到不了列表处理器）。
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::List;
    app.source_control.set_changes_view(ChangesListView::Flat);
    app.source_control.selected_change = Some(0);
    app.source_control.selected_dir = None;
    press(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);
    assert_eq!(app.source_control.changes_view, ChangesListView::Tree);
    press(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);
    assert_eq!(app.source_control.changes_view, ChangesListView::Flat);
    // 只测能到达 SCM 列表处理器的修饰键：SUPER+t（Cmd+T）在上层就被
    // 全局终端拆分快捷键拦截并会启动真实 shell，根本到不了这里的
    // `!has_mod` 判断，也不应在单元测试里触发终端子进程。
    for mods in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
        press(&mut app, KeyCode::Char('t'), mods);
        assert_eq!(
            app.source_control.changes_view,
            ChangesListView::Flat,
            "t + {mods:?} 不应切换显示方式"
        );
    }
    press(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);
    assert_eq!(app.source_control.changes_view, ChangesListView::Tree);

    // Enter 在选中目录上折叠/展开。
    app.source_control.selected_change = None;
    app.source_control.selected_dir =
        Some((ChangeSection::Changes, String::from("docs")));
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.source_control.change_dir_collapsed(ChangeSection::Changes, "docs"));
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(!app.source_control.change_dir_collapsed(ChangeSection::Changes, "docs"));
    // Left 折叠、Right 展开选中的目录。
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert!(app.source_control.change_dir_collapsed(ChangeSection::Changes, "docs"));
    press(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert!(!app.source_control.change_dir_collapsed(ChangeSection::Changes, "docs"));

    // 把 docs 折叠后，选中被隐藏的子目录 docs/guide：Enter/Left/Right 都不应
    // 改变其折叠状态，也不应误折叠其他 section。
    press(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert!(app.source_control.change_dir_collapsed(ChangeSection::Changes, "docs"));
    app.source_control.selected_dir =
        Some((ChangeSection::Changes, String::from("docs/guide")));
    for code in [KeyCode::Enter, KeyCode::Left, KeyCode::Right] {
        press(&mut app, code, KeyModifiers::NONE);
        assert!(
            !app.source_control
                .change_dir_collapsed(ChangeSection::Changes, "docs/guide"),
            "{code:?} 不应影响被折叠隐藏的目录"
        );
    }
    assert!(app.source_control.change_dir_collapsed(ChangeSection::Changes, "docs"));
    assert!(
        !app.source_control
            .section_collapsed(ChangeSection::Changes),
        "隐藏目录上的 Right 不应折叠整个 section"
    );

    // 展开 docs 后，文件行 Enter 正常打开 diff。
    app.source_control.expand_change_dir(ChangeSection::Changes, "docs");
    app.source_control.selected_dir = None;
    app.source_control.selected_change = Some(1); // docs/README.md
    app.source_control.keys = KeyStop::List;
    app.focus = Pane::Tree;
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(rel(&app).as_deref(), Some("docs/README.md"));
    assert_eq!(app.focus, Pane::Editor);
}

/// CHANGES 标题行的切换图标点击与 tooltip 文案（平铺 `Switch CHANGES to
/// tree view` / tree `Switch CHANGES to flat list`），以及点击 tree 目录行
/// 选中并折叠/展开、点击文件行打开 diff。
#[test]
fn changes_view_icon_click_tooltip_and_directory_row_click() {
    use crate::widgets::source_control::ChangesListView;
    let (_tmp, mut app, _hash, _short) = scm_tree_repo_app();
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::Message;
    draw(&mut app, 120, 40);
    let btn = app.source_control.changes_view_btn;
    assert_eq!(btn.width, 1, "宽侧栏应绘制切换图标");
    assert_eq!(
        app.source_control.changes_view,
        ChangesListView::Flat,
        "默认平铺"
    );
    assert_eq!(
        app.ui_tooltip_text_at(btn.x, btn.y).as_deref(),
        Some("Switch CHANGES to tree view")
    );

    // 点击图标切到 tree；tooltip 文案随当前模式变化。
    left_click(&mut app, btn.x, btn.y);
    assert_eq!(app.source_control.changes_view, ChangesListView::Tree);
    draw(&mut app, 120, 40);
    let btn_tree = app.source_control.changes_view_btn;
    assert_eq!(
        app.ui_tooltip_text_at(btn_tree.x, btn_tree.y).as_deref(),
        Some("Switch CHANGES to flat list")
    );

    // 找到 docs 目录行并点击：选中 docs 且折叠。
    let list = app.source_control.last_list_area;
    let docs_y = (list.y..list.y + list.height)
        .find(|&y| {
            app.source_control
                .dir_at_y(y)
                .is_some_and(|(_, path)| path == "docs")
        })
        .expect("tree 下应能命中 docs 目录行");
    left_click(&mut app, list.x + 4, docs_y);
    assert_eq!(app.source_control.keys, KeyStop::List);
    assert_eq!(
        app.source_control.selected_dir,
        Some((
            crate::git::ChangeSection::Changes,
            String::from("docs")
        ))
    );
    assert!(app
        .source_control
        .change_dir_collapsed(crate::git::ChangeSection::Changes, "docs"));
    assert!(app.source_control.entry_at_y(docs_y).is_none());

    // 再次点击同一 docs 行展开，选中仍是 docs。
    draw(&mut app, 120, 40);
    let list = app.source_control.last_list_area;
    let docs_y = (list.y..list.y + list.height)
        .find(|&y| {
            app.source_control
                .dir_at_y(y)
                .is_some_and(|(_, path)| path == "docs")
        })
        .expect("折叠后 docs 目录行仍可见");
    left_click(&mut app, list.x + 4, docs_y);
    assert!(!app
        .source_control
        .change_dir_collapsed(crate::git::ChangeSection::Changes, "docs"));
    assert_eq!(
        app.source_control.selected_dir,
        Some((
            crate::git::ChangeSection::Changes,
            String::from("docs")
        ))
    );

    // 点击 tree 下的文件行（docs/README.md，entries idx 1）打开其 diff。
    draw(&mut app, 120, 40);
    let list = app.source_control.last_list_area;
    let readme_y = (list.y..list.y + list.height)
        .find(|&y| app.source_control.entry_at_y(y) == Some(1))
        .expect("tree 下应能命中 docs/README.md 文件行");
    left_click(&mut app, list.x + 4, readme_y);
    assert_eq!(app.source_control.keys, KeyStop::List);
    assert_eq!(app.source_control.selected_change, Some(1));
    assert_eq!(app.source_control.selected_dir, None);
    assert!(
        matches!(
            &app.editor.diff.as_ref().map(|d| &d.source),
            Some(crate::widgets::diff::DiffSource::HeadVsWorking { rel, .. })
                if rel == "docs/README.md"
        ),
        "点击 tree 文件行应打开对应 diff"
    );
}

/// 历史详情 tree 模式下 F2/F3 与跨文件 hunk 跳转都按详情目录树顺序
/// （docs/guide/intro.md → docs/README.md → src/app/main.rs → root.txt 及
/// 反向），而不是平铺 `detail.entries` 原序；折叠 docs 不影响 F2/F3 的
/// 遍历顺序，且 F2/F3 选中被折叠文件时会展开其祖先目录。
#[test]
fn commit_detail_tree_f2_f3_and_hunk_jump_follow_tree_order() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crate::widgets::command_palette::Command;
    use crate::widgets::source_control::{
        ChangesListView, CommitDetail, CommitDetailMessage, CommitDetailMode,
    };
    let (_tmp, mut app, hash, short) = scm_tree_repo_app();
    let entries = vec![
        ChangeEntry {
            path: "root.txt".into(),
            kind: ChangeKind::CommittedModified,
            ..Default::default()
        },
        ChangeEntry {
            path: "docs/README.md".into(),
            kind: ChangeKind::CommittedModified,
            ..Default::default()
        },
        ChangeEntry {
            path: "src/app/main.rs".into(),
            kind: ChangeKind::CommittedModified,
            ..Default::default()
        },
        ChangeEntry {
            path: "docs/guide/intro.md".into(),
            kind: ChangeKind::CommittedModified,
            ..Default::default()
        },
    ];
    app.source_control.set_detail(CommitDetail {
        root: app.workspace_root().to_path_buf(),
        mode: CommitDetailMode::Single {
            hash: hash.clone(),
            short: short.clone(),
        },
        messages: vec![CommitDetailMessage {
            short: short.clone(),
            text: String::from("change all"),
        }],
        meta: None,
        entries,
    });
    app.source_control.set_changes_view(ChangesListView::Tree);
    app.focus = Pane::Tree;
    app.source_control.keys = KeyStop::List;
    app.source_control.detail_selected = None;
    app.source_control.detail_selected_dir = None;

    let status = format!("Showing docs/guide/intro.md @ {short}");
    // F3：无选中从 tree 顺序第一个 intro.md 开始，依次 README、main、root。
    press(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.detail_selected, Some(3));
    finish_git_view(&mut app, "详情 tree F3 intro.md");
    assert_eq!(app.status, status);
    assert_eq!(app.focus, Pane::Tree, "详情 F3 不移动焦点");
    for (idx, path) in [
        (1, "docs/README.md"),
        (2, "src/app/main.rs"),
        (0, "root.txt"),
    ] {
        press(&mut app, KeyCode::F(3), KeyModifiers::NONE);
        assert_eq!(app.source_control.detail_selected, Some(idx));
        finish_git_view(&mut app, "详情 tree F3 下一个文件");
        assert_eq!(app.status, format!("Showing {path} @ {short}"));
    }
    press(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.detail_selected, Some(0), "详情末尾不回绕");
    assert!(app.git_view_job.is_none(), "末尾不应发起新的加载");
    // F2 反向：root → main → README → intro。
    for (idx, path) in [
        (2, "src/app/main.rs"),
        (1, "docs/README.md"),
        (3, "docs/guide/intro.md"),
    ] {
        press(&mut app, KeyCode::F(2), KeyModifiers::NONE);
        assert_eq!(app.source_control.detail_selected, Some(idx));
        finish_git_view(&mut app, "详情 tree F2 上一个文件");
        assert_eq!(app.status, format!("Showing {path} @ {short}"));
    }
    press(&mut app, KeyCode::F(2), KeyModifiers::NONE);
    assert_eq!(app.source_control.detail_selected, Some(3), "详情开头不回绕");
    assert!(app.git_view_job.is_none());

    // 折叠 docs 后 F2/F3 遍历顺序不变：从 docs/README.md 按 F3 到
    // src/app/main.rs（平铺顺序会到 docs/guide/intro.md），再按 F2 回到
    // README.md 并展开 docs 使选中行可见。
    app.source_control
        .collapse_change_dir(crate::git::ChangeSection::Changes, "docs");
    app.source_control.detail_selected = Some(1);
    press(&mut app, KeyCode::F(3), KeyModifiers::NONE);
    assert_eq!(app.source_control.detail_selected, Some(2));
    finish_git_view(&mut app, "折叠 docs 后详情 F3 到 main.rs");
    assert_eq!(app.status, format!("Showing src/app/main.rs @ {short}"));
    press(&mut app, KeyCode::F(2), KeyModifiers::NONE);
    assert_eq!(app.source_control.detail_selected, Some(1));
    finish_git_view(&mut app, "折叠 docs 后详情 F2 回 README.md");
    assert_eq!(app.status, format!("Showing docs/README.md @ {short}"));
    assert!(
        !app.source_control
            .change_dir_collapsed(crate::git::ChangeSection::Changes, "docs"),
        "F2/F3 选中被折叠文件时应展开祖先目录"
    );

    // 打开 intro.md 并定位到最后一个 hunk，next_change 应跨到 tree 顺序
    // 下一个 README.md（平铺顺序下 intro.md 是末尾，不会跨文件），停在
    // 其首个 hunk；再 previous_change 回到 intro.md 的最后一个 hunk。
    app.open_source_control_entry(3);
    finish_git_view(&mut app, "打开详情 tree intro.md diff");
    assert_eq!(app.status, status);
    let last = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .hunk_starts()
        .last()
        .copied()
        .expect("intro.md 有两个 hunk");
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .jump_to_change_row(last);
    let pos = |app: &App| {
        let d = app.editor.diff.as_ref().expect("diff open");
        d.hunk_position_at(d.action_row())
    };
    app.run_command(Command::from_id("next_change").expect("next_change id"));
    finish_git_view(&mut app, "详情 tree 跨文件 next_change 到 README.md");
    assert_eq!(
        app.source_control.detail_selected,
        Some(1),
        "跨文件 hunk 跳转应选 tree 顺序下一个 README.md"
    );
    assert_eq!(app.status, format!("Showing docs/README.md @ {short}"));
    assert_eq!(pos(&app), (1, 2), "正向跨文件停在目标首个 hunk");
    app.run_command(Command::from_id("previous_change").expect("previous_change id"));
    finish_git_view(&mut app, "详情 tree 跨文件 previous_change 回 intro.md");
    assert_eq!(
        app.source_control.detail_selected,
        Some(3),
        "反向跨文件 hunk 跳转应回 tree 顺序上一个 intro.md"
    );
    assert_eq!(app.status, status);
    assert_eq!(pos(&app), (2, 2), "反向跨文件停在目标最后一个 hunk");
}
