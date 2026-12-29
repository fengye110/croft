//! What each right-click menu holds (#2739), saved as text in
//! `golden/right-click-<spot>.txt`. Before the menus are opened from the
//! keyboard too, the code that finds the item under the pointer and builds
//! its menu is split in two; this ledger is what holds that split to
//! changing nothing a right-click shows or does.
//!
//! Each spot is right-clicked in an app drawn to show it, and the menu is
//! written down: where it opens, how it is drawn, the folder New File would
//! use, which pane then has the keys, and every row with what it runs.
//! Spots whose right-click also picks the item (an Explorer row, a capture,
//! a terminal pane) write what is picked after it. The workspace reads
//! `<ws>` and a commit id `<id>`, the two things that change from run to
//! run. `CROFT_BLESS=1` rewrites the files after a change meant to move a
//! menu.
//!
//! Linux only, like the screen goldens: on macOS the tab and Explorer
//! menus offer Reveal in Finder too, so its files would be others.
//!
//! The keyboard opens the same menus (Show Context Menu: Alt+M, Shift+F10,
//! the Menu key). Its tests below right-click an item, then press the key
//! on the same item, and want the same menu, opened just below the item.

use super::*;
use crossterm::event::{MouseButton, MouseEventKind};
use std::fmt::Write as _;

/// Every file the tests here save, for the check that no golden is orphaned.
pub(super) const RIGHT_CLICK_GOLDENS: [&str; 11] = [
    "right-click-minimap",
    "right-click-commit",
    "right-click-problem",
    "right-click-debug-row",
    "right-click-outline",
    "right-click-capture",
    "right-click-tab",
    "right-click-terminal",
    "right-click-explorer",
    "right-click-gutter",
    "right-click-editor",
];

const W: u16 = 120;
const H: u16 = 40;

fn right_click(app: &mut App, col: u16, row: u16) {
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Right), col, row));
}

fn pane_name(pane: Pane) -> &'static str {
    match pane {
        Pane::Tree => "Tree",
        Pane::Editor => "Editor",
        Pane::Terminal => "Terminal",
    }
}

fn rows(items: &[MenuEntry], depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    for entry in items {
        match entry {
            MenuEntry::Item { label, action } => {
                writeln!(out, "{pad}{label}  =>  {action:?}").unwrap();
            }
            MenuEntry::Submenu { label, items } => {
                writeln!(out, "{pad}{label} >").unwrap();
                rows(items, depth + 1, out);
            }
            MenuEntry::Separator => writeln!(out, "{pad}---").unwrap(),
            MenuEntry::Header(label) => writeln!(out, "{pad}[{label}]").unwrap(),
        }
    }
}

thread_local! {
    /// The menus [`written`] wrote on this thread, by spot, for the
    /// keyboard-route guard (`keyboard_routes.rs`) to read the actions of.
    static SEEN: std::cell::RefCell<Vec<(String, Vec<MenuEntry>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The menus the scene `scene` opens, by spot, as it writes them.
pub(super) fn menus_seen_in(scene: fn()) -> Vec<(String, Vec<MenuEntry>)> {
    SEEN.with(|seen| seen.borrow_mut().clear());
    scene();
    SEEN.with(|seen| std::mem::take(&mut *seen.borrow_mut()))
}

/// The open menu (or that none opened) and where the keys went, as the
/// ledger writes them under the heading `spot`.
fn written(app: &App, spot: &str) -> String {
    let mut out = format!("== {spot}\n");
    match app.context_menu.as_ref() {
        None => out.push_str("no menu\n"),
        Some(menu) => {
            SEEN.with(|seen| {
                seen.borrow_mut()
                    .push((spot.to_string(), menu.items.clone()))
            });
            writeln!(
                out,
                "opens at {:?}, {:?}{}, row {} lit",
                menu.origin,
                menu.look,
                if menu.keyed { ", keyed" } else { "" },
                menu.selected,
            )
            .unwrap();
            writeln!(out, "New File goes in {}", menu.target_dir.display()).unwrap();
            rows(&menu.items, 1, &mut out);
        }
    }
    writeln!(out, "keys: {}", pane_name(app.focus)).unwrap();
    out
}

/// `text` as the ledger saves it: the workspace as `<ws>` (both spellings
/// of a temp folder behind a symlink) and every commit id as `<id>`.
fn saved(text: &str, root: &Path) -> String {
    let mut text = text.to_string();
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    for r in [canonical.as_path(), root] {
        text = text.replace(&r.display().to_string(), "<ws>");
    }
    no_commit_ids(&text)
}

fn check(name: &str, text: &str, root: &Path) {
    super::golden::check_text(name, &saved(text, root));
}

/// The first row in `rows` of `area` that `hit` names, for aiming a click.
fn row_where(area: Rect, mut hit: impl FnMut(u16) -> bool) -> u16 {
    (area.y..area.y + area.height)
        .find(|&y| hit(y))
        .unwrap_or_else(|| panic!("no row in {area:?} answers"))
}

/// Repo with an extra `"add b"` commit and Source Control commit graph populated.
fn commit_graph_app() -> (tempfile::TempDir, App) {
    let tmp = make_committed_repo();
    let p = tmp.path();
    std::fs::write(p.join("b.txt"), "b\n").unwrap();
    assert!(git_succeeds(p, &["add", "."]) && git_succeeds(p, &["commit", "-qm", "add b"]));
    let mut app = App::new(p.to_path_buf()).unwrap();
    app.sidebar_view = SidebarView::SourceControl;
    app.show_tree = true;
    app.source_control.status.in_repo = true;
    app.commit_graph
        .set_rows(crate::git::layout_graph(crate::git::commit_graph(p, 100)));
    (tmp, app)
}

/// App with `hello.rs` and the given `rustc` warning lines loaded into PROBLEMS.
fn problems_app(warnings: &[(u32, &str)], open_file: bool) -> (tempfile::TempDir, App) {
    use crate::lsp::manager::{Diagnostic, DiagnosticSeverity};
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("hello.rs");
    std::fs::write(&file, "fn f0() {}\nfn f1() {}\nfn f2() {}\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    if open_file {
        app.editor.open_pinned(&file).unwrap();
    }
    let diags = warnings
        .iter()
        .map(|&(line, message)| Diagnostic {
            start_line: line,
            start_char: 3,
            end_line: line,
            end_char: 5,
            severity: DiagnosticSeverity::Warning,
            message: message.into(),
            tags: Default::default(),
            code: None,
            origin: None,
        })
        .collect();
    let mut by_server = std::collections::HashMap::new();
    by_server.insert(String::from("rustc"), diags);
    app.lsp.diagnostics.insert(file, by_server);
    app.rebuild_problems();
    app.bottom_panel_tab = BottomPanelTab::Problems;
    (tmp, app)
}

/// App with two captured lines ready on the CAPTURES bottom-panel tab.
fn captures_app() -> (tempfile::TempDir, App) {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    for message in ["Build failed", "Test failed"] {
        app.captures.push(crate::widgets::captures::CapturedLine {
            pane: "zsh".into(),
            shell_pid: None,
            message: message.into(),
            line: format!("error: {message}"),
            anchor: None,
        });
    }
    app.bottom_panel_tab = BottomPanelTab::Captures;
    (tmp, app)
}

pub(super) fn the_minimap_menu() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("long.rs");
    let body: String = (0..300)
        .map(|i| format!("fn f{i}() {{ let value = {i}; }}\n"))
        .collect();
    std::fs::write(&path, body).unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.inline_protocol = crate::iterm2_inline::InlineImageProtocol::None;
    app.cell_pixel = None;
    app.editor.open(&path).unwrap();
    draw(&mut app, 160, H);
    let strip = app.minimap.img_rect;
    assert!(strip.width > 0, "the minimap is drawn");
    right_click(&mut app, strip.x + 1, strip.y + 2);
    check(
        "right-click-minimap",
        &written(&app, "the minimap strip"),
        tmp.path(),
    );
}

fn the_commit_menu() {
    let (tmp, mut app) = commit_graph_app();
    draw(&mut app, W, H);
    let area = app.commit_graph.last_area;
    let y = row_where(area, |y| {
        app.commit_graph
            .commit_at(y)
            .is_some_and(|c| c.summary == "add b")
    });
    let commit = app.commit_graph.commit_at(y).cloned().unwrap();
    right_click(&mut app, area.x + 4, y);
    // The commit's own ids, by value: `core.abbrev` can make the short one
    // as few as 4 digits, which `no_commit_ids` leaves alone.
    let text = written(&app, "a COMMITS row")
        .replace(&commit.hash, "<id>")
        .replace(&commit.short_hash, "<id>");
    check("right-click-commit", &text, tmp.path());
}

fn the_problem_menu() {
    let (tmp, mut app) = problems_app(&[(2, "function `f2` is never used")], true);
    app.focus_pane(Pane::Editor);
    draw(&mut app, W, H);
    let list = app.problems.last_area;
    let y = row_where(list, |y| app.problems.diagnostic_at(y).is_some());
    right_click(&mut app, list.x + 30, y);
    check(
        "right-click-problem",
        &written(&app, "a PROBLEMS row"),
        tmp.path(),
    );
}

fn the_debug_row_menus() {
    use crate::widgets::run_debug::{DebugRow, DebugRowKind};
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.sidebar_view = SidebarView::RunDebug;
    app.show_tree = true;
    let row = |kind| DebugRow { indent: 0, kind };
    let variable = |name: &str, evaluate: Option<&str>| DebugRowKind::Variable {
        parent_ref: 1,
        reference: 0,
        expandable: false,
        expanded: false,
        name: name.into(),
        value: "42".into(),
        type_name: "int".into(),
        evaluate_name: evaluate.map(String::from),
    };
    let rows_shown = [
        (
            "the CALL STACK header",
            DebugRowKind::Header {
                title: "CALL STACK".into(),
                open: true,
            },
        ),
        (
            "a frame",
            DebugRowKind::Frame {
                id: 11,
                selected: true,
                name: "main".into(),
                location: "s.py:6".into(),
            },
        ),
        (
            "a scope",
            DebugRowKind::Scope {
                name: "Locals".into(),
                index: 0,
                open: None,
            },
        ),
        (
            "a variable with an expression",
            variable("count", Some("self.count")),
        ),
        ("a variable without one", variable("tmp", None)),
        (
            "a watch",
            DebugRowKind::Watch {
                index: 0,
                expression: "len(items)".into(),
                value: "3".into(),
                available: true,
                changed: false,
                pending: false,
                reference: 0,
                expandable: false,
                expanded: false,
            },
        ),
    ];
    app.run_debug.debug_active = true;
    app.run_debug.debug_rows = rows_shown.iter().map(|(_, k)| row(k.clone())).collect();
    let mut text = String::new();
    for (i, (spot, _)) in rows_shown.iter().enumerate() {
        app.context_menu = None;
        draw(&mut app, W, H);
        let area = app.run_debug.last_area;
        let y = row_where(area, |y| app.run_debug.debug_row_at(y) == Some(i));
        right_click(&mut app, area.x + 3, y);
        text.push_str(&written(&app, &format!("Run and Debug: {spot}")));
    }
    check("right-click-debug-row", &text, tmp.path());
}

pub(super) fn the_outline_menu() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("lib.rs");
    std::fs::write(&file, "fn a() {\n    1\n}\nfn b() {\n    2\n}").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&file).unwrap();
    if !app.explorer_views.is_visible(ExplorerView::Outline) {
        app.toggle_explorer_view(ExplorerView::Outline);
    }
    app.outline.collapsed = false;
    let symbols = app.compute_syntax_outline(&file);
    app.outline.set_symbols(file.clone(), symbols);
    draw(&mut app, W, H);
    let area = app.outline.last_area;
    let y = row_where(area, |y| {
        app.outline
            .row_at(y)
            .is_some_and(|i| app.outline.symbols()[i].name == "b")
    });
    right_click(&mut app, area.x + 2, y);
    check(
        "right-click-outline",
        &written(&app, "an OUTLINE row"),
        tmp.path(),
    );
}

fn the_capture_menu() {
    let (tmp, mut app) = captures_app();
    app.focus_pane(Pane::Editor);
    draw(&mut app, W, H);
    let area = app.captures.last_area;
    let (x, y) = (area.y..area.y + area.height)
        .flat_map(|y| (area.x..area.x + area.width).map(move |x| (x, y)))
        .find(|&(x, y)| app.captures.row_at(x, y) == Some(1))
        .expect("the second capture is drawn");
    right_click(&mut app, x, y);
    let mut text = written(&app, "the second CAPTURES row");
    let picked = app.captures.selected_entry().map(|c| c.message.clone());
    writeln!(text, "picked capture {picked:?}").unwrap();
    check("right-click-capture", &text, tmp.path());
}

pub(super) fn the_tab_menus() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    for name in ["a.rs", "b.rs", "c.rs"] {
        let path = tmp.path().join(name);
        std::fs::write(&path, "fn main() {}\n").unwrap();
        app.editor.open_pinned(&path).unwrap();
    }
    let mut text = String::new();
    for (i, spot) in ["the first tab", "the middle tab", "the last tab"]
        .iter()
        .enumerate()
    {
        app.context_menu = None;
        app.focus_pane(Pane::Tree);
        draw(&mut app, W, H);
        let full = app.editor.last_full_area;
        let (x, y) = (full.y..full.y + 2)
            .flat_map(|y| (full.x..full.x + full.width).map(move |x| (x, y)))
            .find(|&(x, y)| app.editor.tab_at(x, y) == Some(i))
            .unwrap_or_else(|| panic!("{spot} is drawn"));
        right_click(&mut app, x, y);
        text.push_str(&written(&app, spot));
    }
    check("right-click-tab", &text, tmp.path());
}

fn the_terminal_menus() {
    let (tmp, mut app, _term) = app_with_terminal_panes(1);
    let mut text = String::new();
    let aim = |app: &mut App, idx: usize, spot: &str, text: &mut String| {
        app.context_menu = None;
        app.focus_pane(Pane::Editor);
        draw(app, 160, 30);
        let area = app.terminals[idx].last_area;
        right_click(app, area.x + area.width / 2, area.y + area.height / 2);
        text.push_str(&written(app, spot));
        writeln!(text, "active pane {}", app.active_terminal).unwrap();
    };
    aim(&mut app, 0, "a lone terminal", &mut text);
    app.split_terminal().unwrap();
    app.split_terminal().unwrap();
    aim(&mut app, 1, "the middle of three terminals", &mut text);
    app.broadcast_input = true;
    aim(
        &mut app,
        1,
        "the middle of three terminals, broadcasting",
        &mut text,
    );
    app.broadcast_input = false;
    app.toggle_terminal_collapse(0);
    app.context_menu = None;
    draw(&mut app, 160, 30);
    let strip = app.panel_hits.collapsed_strips[0];
    right_click(&mut app, strip.x, strip.y + 1);
    text.push_str(&written(&app, "a folded terminal's strip"));
    writeln!(text, "active pane {}", app.active_terminal).unwrap();
    check("right-click-terminal", &text, tmp.path());
}

fn the_explorer_menus() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(root.join("README.md"), "# hi\n").unwrap();
    std::fs::write(root.join("notes.txt"), "n\n").unwrap();
    let mut app = App::new(root.to_path_buf()).unwrap();
    app.sidebar_view = SidebarView::Explorer;
    app.show_tree = true;
    let mut text = String::new();
    let picked = |app: &App, text: &mut String| {
        let name = |p: &Path| p.strip_prefix(root).unwrap_or(p).display().to_string();
        let mut marked: Vec<String> = app.tree.marked.iter().map(|p| name(p)).collect();
        marked.sort();
        let selected = app
            .tree
            .nodes
            .get(app.tree.selected)
            .map(|n| name(&n.path))
            .unwrap_or_default();
        writeln!(text, "selected {selected:?}, marked {marked:?}").unwrap();
    };
    let row_of = |app: &App, name: &str| {
        let i = app
            .tree
            .nodes
            .iter()
            .position(|n| n.path == root.join(name))
            .unwrap_or_else(|| panic!("{name} is in the tree"));
        row_where(app.tree.last_area, |y| app.tree.node_at_y(y) == Some(i))
    };
    for (spot, name) in [("a folder row", "src"), ("a file row", "README.md")] {
        app.context_menu = None;
        app.focus_pane(Pane::Editor);
        draw(&mut app, W, H);
        let (x, y) = (app.tree.last_area.x + 3, row_of(&app, name));
        right_click(&mut app, x, y);
        text.push_str(&written(&app, spot));
        picked(&app, &mut text);
    }
    // Two marked rows: a right-click on one of them keeps both.
    app.context_menu = None;
    app.tree.marked.clear();
    app.tree.marked.insert(root.join("README.md"));
    app.tree.marked.insert(root.join("notes.txt"));
    draw(&mut app, W, H);
    let (x, y) = (app.tree.last_area.x + 3, row_of(&app, "notes.txt"));
    right_click(&mut app, x, y);
    text.push_str(&written(&app, "one of two marked rows"));
    picked(&app, &mut text);
    // Below the last row: the workspace's own menu.
    app.context_menu = None;
    draw(&mut app, W, H);
    let area = app.tree.last_area;
    let y = row_where(area, |y| {
        y > area.y && app.tree.node_at_y(y).is_none() && app.tree.sticky_row_at(y).is_none()
    });
    right_click(&mut app, area.x + 3, y);
    text.push_str(&written(&app, "the empty space below the rows"));
    picked(&app, &mut text);
    check("right-click-explorer", &text, root);
}

pub(super) fn the_gutter_menus() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("prog.py");
    std::fs::write(&f, "l1\nl2\nl3\nl4\nl5\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Tree);
    draw(&mut app, W, H);
    let col = app.editor.last_inner.x;
    let row = app.editor.last_inner.y + 2;
    right_click(&mut app, col, row);
    let mut text = written(&app, "the gutter of line 3");
    app.context_menu = None;
    app.editor
        .breakpoints
        .entry(f.clone())
        .or_default()
        .insert(3);
    app.editor
        .breakpoint_conditions
        .entry(f.clone())
        .or_default()
        .insert(3, "x > 1".into());
    app.editor
        .breakpoint_logs
        .entry(f.clone())
        .or_default()
        .insert(3, "x is {x}".into());
    right_click(&mut app, col, row);
    text.push_str(&written(
        &app,
        "the gutter of line 3, with a conditional logpoint",
    ));
    check("right-click-gutter", &text, tmp.path());
}

fn the_editor_menus() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("main.rs");
    std::fs::write(&f, "fn main() {\n    let total = 1;\n}\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Tree);
    draw(&mut app, W, H);
    let x = app.editor.last_inner.x + app.editor.last_gutter_width + 6;
    let y = app.editor.last_inner.y + 1;
    right_click(&mut app, x, y);
    let mut text = written(&app, "the text, nothing selected");
    app.context_menu = None;
    app.editor.selection = Some(crate::widgets::editor::EditorSelection {
        anchor: (1, 4),
        head: (1, 9),
    });
    right_click(&mut app, x, y);
    text.push_str(&written(&app, "the text, a word selected"));
    check("right-click-editor", &text, tmp.path());
}

/// 调试暂停时编辑器正文右键提供 “Add to Watch”（鼠标下的标识符或单行选区）
/// 与当前行的 “Add Breakpoint”/“Remove Breakpoint”；非暂停状态不出现。
#[test]
fn editor_debug_menu_adds_watch_and_toggles_breakpoint() {
    use crate::widgets::editor::EditorSelection;

    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("main.rs");
    std::fs::write(&f, "fn main() {\n    let total = count + 1;\n}\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    draw(&mut app, W, H);

    let line = app.editor.lines[1].clone();
    let count_start = line.find("count").unwrap();
    let count_col = count_start + 2;
    let digit_col = line.find('1').unwrap();
    assert_eq!(line.as_bytes()[digit_col], b'1');
    let x_count = app.editor.last_inner.x + app.editor.last_gutter_width + count_col as u16;
    let x_digit = app.editor.last_inner.x + app.editor.last_gutter_width + digit_col as u16;
    let y_line = app.editor.last_inner.y + 1;
    let menu_action = |app: &App, label: &str| -> Option<MenuAction> {
        app.context_menu
            .as_ref()?
            .items
            .iter()
            .find_map(|entry| match entry {
                MenuEntry::Item { label: l, action } if l.as_str() == label => Some(action.clone()),
                _ => None,
            })
    };

    // 非调试与运行中（未暂停）都不显示调试右键项。
    for (active, paused) in [(false, false), (true, false)] {
        app.run_debug.debug_active = active;
        app.run_debug.debug_paused = paused;
        app.context_menu = None;
        right_click(&mut app, x_count, y_line);
        assert!(
            menu_action(&app, "Add to Watch").is_none(),
            "active={active} paused={paused} 不应有 Add to Watch"
        );
        assert!(
            menu_action(&app, "Add Breakpoint").is_none(),
            "active={active} paused={paused} 不应有 Add Breakpoint"
        );
    }
    app.run_debug.debug_active = true;
    app.run_debug.debug_paused = true;

    // 暂停时右键变量：同时出现 Add to Watch 和 Add Breakpoint。
    app.context_menu = None;
    right_click(&mut app, x_count, y_line);
    assert_eq!(
        menu_action(&app, "Add to Watch"),
        Some(MenuAction::AddDebugWatch("count".into()))
    );
    assert_eq!(
        menu_action(&app, "Add Breakpoint"),
        Some(MenuAction::ToggleBreakpointAt { line: 2 })
    );

    // 键盘入口（Shift+F10）打开同一组编辑器调试项。
    app.context_menu = None;
    app.editor.cursor_row = 1;
    app.editor.cursor_col = count_col;
    shift_f10(&mut app);
    assert_eq!(
        menu_action(&app, "Add to Watch"),
        Some(MenuAction::AddDebugWatch("count".into()))
    );
    assert_eq!(
        menu_action(&app, "Add Breakpoint"),
        Some(MenuAction::ToggleBreakpointAt { line: 2 })
    );

    // 执行 Add to Watch：表达式进入 WATCH。
    let action = menu_action(&app, "Add to Watch").unwrap();
    app.context_menu = None;
    app.dispatch_menu_action(action, tmp.path().to_path_buf());
    assert_eq!(app.watch_exprs, vec![String::from("count")]);
    assert_eq!(app.status, "Watching count");
    // 无活动会话时 refresh_debug_panel 会把调试状态复位，重新置为暂停。
    app.run_debug.debug_active = true;
    app.run_debug.debug_paused = true;

    // 执行 Add Breakpoint：第 2 行设断点，再次右键变成 Remove Breakpoint。
    app.context_menu = None;
    right_click(&mut app, x_count, y_line);
    let action = menu_action(&app, "Add Breakpoint").expect("未设断点时显示 Add Breakpoint");
    assert_eq!(action, MenuAction::ToggleBreakpointAt { line: 2 });
    app.context_menu = None;
    app.dispatch_menu_action(action, tmp.path().to_path_buf());
    assert!(
        app.editor
            .breakpoints
            .get(&f)
            .is_some_and(|lines| lines.contains(&2))
    );
    assert_eq!(app.status, "Breakpoint set at main.rs:2");

    app.context_menu = None;
    right_click(&mut app, x_count, y_line);
    assert!(menu_action(&app, "Add Breakpoint").is_none());
    let action = menu_action(&app, "Remove Breakpoint").expect("已设断点后显示 Remove Breakpoint");
    assert_eq!(action, MenuAction::ToggleBreakpointAt { line: 2 });
    app.context_menu = None;
    app.dispatch_menu_action(action, tmp.path().to_path_buf());
    assert!(
        !app.editor
            .breakpoints
            .get(&f)
            .is_some_and(|lines| lines.contains(&2))
    );
    assert_eq!(app.status, "Breakpoint removed from main.rs:2");

    // 纯数字不是变量：没有 Add to Watch，但当前行断点项仍在。
    app.context_menu = None;
    right_click(&mut app, x_digit, y_line);
    assert!(menu_action(&app, "Add to Watch").is_none(), "数字不是变量");
    assert_eq!(
        menu_action(&app, "Add Breakpoint"),
        Some(MenuAction::ToggleBreakpointAt { line: 2 })
    );

    // 单行选区优先作为 watch 表达式（即使右键落在数字上）。
    app.editor.selection = Some(EditorSelection {
        anchor: (1, count_start),
        head: (1, count_start + "count + 1".len()),
    });
    app.context_menu = None;
    right_click(&mut app, x_digit, y_line);
    assert_eq!(
        menu_action(&app, "Add to Watch"),
        Some(MenuAction::AddDebugWatch("count + 1".into())),
        "单行选区应优先于鼠标下的词"
    );

    // 只含空白的单行选区回退到鼠标下的标识符。
    app.editor.selection = Some(EditorSelection {
        anchor: (1, 0),
        head: (1, 4),
    });
    app.context_menu = None;
    right_click(&mut app, x_count, y_line);
    assert_eq!(
        menu_action(&app, "Add to Watch"),
        Some(MenuAction::AddDebugWatch("count".into()))
    );

    // 跨行选区同样回退到鼠标下的标识符。
    app.editor.selection = Some(EditorSelection {
        anchor: (0, 0),
        head: (1, count_start + 5),
    });
    app.context_menu = None;
    right_click(&mut app, x_count, y_line);
    assert_eq!(
        menu_action(&app, "Add to Watch"),
        Some(MenuAction::AddDebugWatch("count".into()))
    );
    app.editor.selection = None;

    // 无文件路径的文本视图没有断点项，但仍可 watch 鼠标下的标识符。
    app.editor.path = None;
    app.context_menu = None;
    right_click(&mut app, x_count, y_line);
    assert!(
        menu_action(&app, "Add Breakpoint").is_none(),
        "无文件路径时不提供断点项"
    );
    assert_eq!(
        menu_action(&app, "Add to Watch"),
        Some(MenuAction::AddDebugWatch("count".into()))
    );
    app.context_menu = None;
}

/// 鼠标下的 watch 表达式解析：标识符、成员/下标访问链与边界。
#[test]
fn editor_watch_path_parses_member_chains() {
    use crate::app::right_click::watch_path_in_line;
    let at = |line: &str, needle: &str, offset: usize| {
        let col = line.find(needle).expect("needle 在行内") + offset;
        watch_path_in_line(line, col)
    };

    // 普通标识符与运算符边界。
    assert_eq!(
        at("let x = count + 1;", "count", 2).as_deref(),
        Some("count")
    );
    // 紧邻右侧的空格仍回退到该链。
    assert_eq!(
        at("let x = count + 1;", "count", 5).as_deref(),
        Some("count")
    );
    assert_eq!(at("let x = count + 1;", "1", 0), None, "数字不是变量");
    assert_eq!(at("let x = count + 1;", "+", 0), None);
    assert_eq!(at("let x = 1.5;", "1", 0), None, "浮点字面量不是变量");

    // `.`、`->`、`[i]` 及其组合：点击链的哪一处都返回完整表达式。
    for (line, needle, offset, expected) in [
        ("let v = payload.bytes;", "payload", 0, "payload.bytes"),
        ("let v = payload.bytes;", "bytes", 2, "payload.bytes"),
        ("let v = payload.bytes;", ".", 0, "payload.bytes"),
        ("let v = port->head;", "port", 1, "port->head"),
        ("let v = port->head;", "->", 1, "port->head"),
        ("let v = port->head;", "head", 1, "port->head"),
        (
            "let v = channels[1].head;",
            "channels",
            2,
            "channels[1].head",
        ),
        ("let v = channels[1].head;", "1", 0, "channels[1].head"),
        ("let v = g_ports[0].valid;", "valid", 2, "g_ports[0].valid"),
        ("let v = arr[i + 1].field;", "field", 1, "arr[i + 1].field"),
        ("let v = a . b -> c;", "c", 0, "a . b -> c"),
        ("let v = p->next->field;", "field", 1, "p->next->field"),
        ("let v = foo.bar + baz.qux;", "baz", 1, "baz.qux"),
        ("let v = foo.bar + baz.qux;", "bar", 1, "foo.bar"),
    ] {
        assert_eq!(
            at(line, needle, offset).as_deref(),
            Some(expected),
            "line={line:?} needle={needle:?}"
        );
    }

    // 数组声明里的维度不属于访问链：右键 g_ports[2]（哪怕点在 [2] 上也一样）
    // 应只加入变量名 g_ports。
    for (line, needle, offset, expected) in [
        (
            "struct lane_port g_ports[2] = {0};",
            "g_ports",
            2,
            "g_ports",
        ),
        ("struct lane_port g_ports[2] = {0};", "[2]", 1, "g_ports"),
        ("static const char *names[4];", "names", 2, "names"),
        ("int m[2][3];", "m", 0, "m"),
        ("void f(int arr[10])", "arr", 1, "arr"),
        ("lane_port *g_ports[2];", "g_ports", 2, "g_ports"),
        ("    lane_port *g_ports[2];", "g_ports", 2, "g_ports"),
        ("int x; lane_port *g2[2];", "g2", 1, "g2"),
        ("void f(const char *arr[10])", "arr", 1, "arr"),
    ] {
        assert_eq!(
            at(line, needle, offset).as_deref(),
            Some(expected),
            "数组声明 line={line:?} needle={needle:?}"
        );
    }
    // 真正的下标访问仍保留下标；括号/标签里的表达式不会因为没有类型词
    // 就走进 typedef 指针数组声明的语句开头分支。参数中的无类型词
    // typedef 指针数组保守地保持访问链（与函数调用实参 `foo(x & b[0])`
    // 纯文本无法区分）。
    for (line, needle, offset, expected) in [
        ("arr[0] = value;", "arr", 1, "arr[0]"),
        ("return arr[0];", "arr", 1, "arr[0]"),
        ("int x = arr[0];", "arr", 1, "arr[0]"),
        ("let v = a * b[0];", "b", 1, "b[0]"),
        ("if (x * b[0]) {", "b", 1, "b[0]"),
        ("foo(x & b[0]);", "b", 1, "b[0]"),
        ("if (ready && buf[0])", "buf", 1, "buf[0]"),
        ("default: arr[2] = 0;", "arr", 1, "arr[2]"),
        ("label: arr[2] = 0;", "arr", 1, "arr[2]"),
        ("void f(lane_port *arr[10])", "arr", 1, "arr[10]"),
    ] {
        assert_eq!(
            at(line, needle, offset).as_deref(),
            Some(expected),
            "下标访问 line={line:?} needle={needle:?}"
        );
    }

    // 未闭合下标、运算符、孤立箭头与空白不产生表达式。
    assert_eq!(
        watch_path_in_line("let v = arr[0;", 8),
        Some(String::from("arr"))
    );
    assert_eq!(watch_path_in_line("let v = arr[0;", 11), None);
    assert_eq!(watch_path_in_line("let v = a + b;", 10), None);
    assert_eq!(watch_path_in_line("let v = a + b;", 11), None);
    assert_eq!(watch_path_in_line("let v = a->;", 10), None);
}

/// #2739: golden ledgers for editor-area right-click menus (editor body,
/// gutter, tab strip, and minimap).
#[test]
fn editor_right_click_menu_goldens() {
    the_editor_menus();
    the_gutter_menus();
    the_tab_menus();
    the_minimap_menu();
}

/// #2739: golden ledgers for sidebar right-click menus (Explorer, Outline,
/// Source Control Commits, and Run and Debug rows).
#[test]
fn sidebar_right_click_menu_goldens() {
    the_explorer_menus();
    the_outline_menu();
    the_commit_menu();
    the_debug_row_menus();
}

/// #2739: golden ledgers for bottom-panel right-click menus (Terminal panes,
/// Captures, and Problems).
#[test]
fn bottom_panel_right_click_menu_goldens() {
    the_terminal_menus();
    the_capture_menu();
    the_problem_menu();
}

/// `written` without where the menu opens, which a key and a click give
/// differently.
fn wherever(text: &str) -> String {
    text.lines()
        .map(|line| match line.strip_prefix("opens at ") {
            Some(rest) => format!("opens {}", rest.split_once("), ").map_or(rest, |(_, r)| r)),
            None => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn shift_f10(app: &mut App) {
    app.handle_key(key(KeyCode::F(10), KeyModifiers::SHIFT))
        .unwrap();
}

/// Right-click at `(x, y)`, then close the menu and press Shift+F10: the
/// two menus, as `written` gives them under `spot` without their spots.
fn clicked_then_keyed(app: &mut App, x: u16, y: u16, spot: &str) -> (String, String) {
    let focus = app.focus;
    right_click(app, x, y);
    let clicked = wherever(&written(app, spot));
    app.context_menu = None;
    app.focus_pane(focus);
    shift_f10(app);
    (clicked, wherever(&written(app, spot)))
}

fn opened_at(app: &App) -> (u16, u16) {
    app.context_menu.as_ref().expect("a menu is open").origin
}

fn text_app() -> (tempfile::TempDir, App) {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("main.rs");
    std::fs::write(&f, "fn main() {\n    let total = 1;\n}\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    app.editor.cursor_row = 1;
    app.editor.cursor_col = 5;
    draw(&mut app, W, H);
    (tmp, app)
}

/// #2739: Alt+M, Shift+F10 and the Menu key in the editor open the text menu
/// matching a right-click on the caret just below it, while bare F10 and
/// Ctrl+F10 are left to debug stepping. Every right-click menu also labels
/// Alt+M on its bottom edge.
#[test]
fn show_context_menu_keys_in_editor_match_right_click_and_ignore_plain_f10() {
    assert!(!is_show_context_menu_key(key(
        KeyCode::F(10),
        KeyModifiers::NONE
    )));
    assert!(!is_show_context_menu_key(key(
        KeyCode::F(10),
        KeyModifiers::CONTROL
    )));
    assert!(is_show_context_menu_key(key(
        KeyCode::Char('m'),
        KeyModifiers::ALT
    )));

    let (_tmp, mut app) = text_app();
    let (x, y) = app.editor.cursor_screen_pos().expect("the caret is drawn");
    let (clicked, keyed) = clicked_then_keyed(&mut app, x, y, "the caret");
    assert!(
        keyed.contains("GoToDefinitionAt { row: 1, col: 5 }"),
        "{keyed}"
    );
    assert_eq!(keyed, clicked);
    assert_eq!(opened_at(&app), (x, y + 1), "just below the caret");

    let by_shift_f10 = written(&app, "the caret");
    app.context_menu = None;
    app.handle_key(key(KeyCode::Menu, KeyModifiers::NONE))
        .unwrap();
    assert!(app.context_menu.is_some(), "the Menu key opened a menu");
    assert_eq!(written(&app, "the caret"), by_shift_f10);
    app.context_menu = None;
    app.handle_key(key(KeyCode::Char('m'), KeyModifiers::ALT))
        .unwrap();
    assert!(app.context_menu.is_some(), "Alt+M opened a menu");
    assert_eq!(written(&app, "the caret"), by_shift_f10);

    // The bottom edge names the chord that reopened it, in either menu look.
    let expected: String = crate::app::menus::context_menu_shortcut_hint(cfg!(target_os = "macos"))
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    for theme in [crate::theme::Theme::default(), crate::theme::Theme::BLACK] {
        app.theme = theme;
        let r = app.menu_rect().expect("Alt+M menu laid out");
        let buf = draw_buffer(&mut app, W, H);
        let bottom: String = (r.x..r.right())
            .map(|x| buf[(x, r.y + r.height - 1)].symbol())
            .collect();
        let compact: String = bottom.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(
            compact.contains(&expected),
            "{theme:?}: bottom edge {bottom:?} does not name {expected:?}"
        );
    }

    // 菜单、Prompt 或模态确认框已打开时，Alt+M / Shift+F10 不得穿透或重置菜单选区。
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    let sel_before = app.context_menu.as_ref().unwrap().selected;
    app.handle_key(key(KeyCode::Char('m'), KeyModifiers::ALT))
        .unwrap();
    assert_eq!(
        app.context_menu.as_ref().unwrap().selected,
        sel_before,
        "Alt+M while menu is open must not reopen/reset it"
    );
    app.context_menu = None;
    app.prompt = Some(crate::app::Prompt {
        label: String::from("New file"),
        buffer: String::new(),
        caret: 0,
        anchor: None,
        kind: crate::app::PromptKind::SaveAs,
        target_dir: app.workspace_root().to_path_buf(),
        error: None,
    });
    app.handle_key(key(KeyCode::Char('m'), KeyModifiers::ALT))
        .unwrap();
    assert!(
        app.context_menu.is_none(),
        "Alt+M must not open a menu over an active prompt"
    );
    app.handle_key(key(KeyCode::F(10), KeyModifiers::SHIFT))
        .unwrap();
    assert!(
        app.context_menu.is_none(),
        "Shift+F10 must not open a menu over an active prompt"
    );
    app.prompt = None;

    // 三个模态确认框打开时，Alt+M 与 Shift+F10 均不得穿透弹出右键菜单。
    let root = app.workspace_root().to_path_buf();
    for kind in ["pending_local_open", "pending_discard", "pending_diff_open_create"] {
        match kind {
            "pending_local_open" => app.pending_local_open = Some(String::from("https://example.com")),
            "pending_discard" => {
                app.pending_discard = Some(crate::app::PendingDiscard {
                    root: root.clone(),
                    rel_path: String::from("a.rs"),
                    untracked: false,
                    staged: false,
                });
            }
            "pending_diff_open_create" => {
                app.pending_diff_open_create = Some(crate::app::PendingDiffOpenCreate {
                    root: root.clone(),
                    path: root.join("missing.rs"),
                });
            }
            _ => unreachable!(),
        }
        for chord in [
            key(KeyCode::Char('m'), KeyModifiers::ALT),
            key(KeyCode::F(10), KeyModifiers::SHIFT),
        ] {
            app.handle_key(chord).unwrap();
            assert!(
                app.context_menu.is_none(),
                "{kind}: {chord:?} must not open a context menu over a confirm modal"
            );
        }
        app.pending_local_open = None;
        app.pending_discard = None;
        app.pending_diff_open_create = None;
    }
}

/// #2739, #2748: Shift+F10 across sidebar views opens the focused row's menu
/// just below it (Explorer, Source Control Commits, Run and Debug rows) and
/// opens nothing where no right-click menu exists (Search).
#[test]
fn shift_f10_in_sidebar_views_matches_right_click_or_stays_closed() {
    // 1. Explorer: selected file row.
    {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("README.md"), "# hi\n").unwrap();
        let mut app = App::new(root.to_path_buf()).unwrap();
        app.sidebar_view = SidebarView::Explorer;
        app.show_tree = true;
        app.focus_pane(Pane::Tree);
        let idx = app
            .tree
            .nodes
            .iter()
            .position(|n| n.path == root.join("README.md"))
            .unwrap();
        app.tree.select_replace(idx);
        draw(&mut app, W, H);
        let area = app.tree.last_area;
        let y = row_where(area, |y| app.tree.node_at_y(y) == Some(idx));
        let (clicked, keyed) = clicked_then_keyed(&mut app, area.x + 3, y, "README.md");
        assert!(
            keyed.contains("Rename(\"") && keyed.contains("README.md"),
            "{keyed}"
        );
        assert_eq!(keyed, clicked);
        assert_eq!(opened_at(&app).1, y + 1, "just below the row");
    }

    // 2. Source Control COMMITS: picked commit row.
    {
        let (_tmp, mut app) = commit_graph_app();
        app.focus_pane(Pane::Tree);
        app.source_control.keys = crate::widgets::source_control::KeyStop::Commits;
        app.commit_graph.select(1);
        draw(&mut app, W, H);
        let area = app.commit_graph.last_area;
        let y = row_where(area, |y| app.commit_graph.row_index_at(y) == Some(1));
        // 键盘菜单按选中行节点 lane 识别分支线，与右键该行分支连线的菜单一致。
        let x = (area.x + 1..area.x.saturating_add(8))
            .find(|&x| app.commit_graph.rail_branch_at(x, y).is_some())
            .expect("选中的 commit 行应有可识别的分支连线");
        let (clicked, keyed) = clicked_then_keyed(&mut app, x, y, "the picked commit");
        assert!(keyed.contains("Cherry-Pick"), "{keyed}");
        assert!(
            keyed.contains("Show Only This Branch ("),
            "键盘打开提交菜单也应提供分支线菜单项：{keyed}"
        );
        assert_eq!(keyed, clicked);
        assert_eq!(opened_at(&app).1, y + 1, "just below the row");
    }

    // 3. Run and Debug (#2748): keyboard-selected variable row.
    {
        use crate::widgets::run_debug::{DebugRow, DebugRowKind};
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.sidebar_view = SidebarView::RunDebug;
        app.show_tree = true;
        app.focus_pane(Pane::Tree);
        let row = |kind| DebugRow { indent: 1, kind };
        app.run_debug.debug_active = true;
        app.run_debug.debug_rows = vec![
            row(DebugRowKind::Header {
                title: "CALL STACK".into(),
                open: true,
            }),
            row(DebugRowKind::Frame {
                id: 11,
                selected: true,
                name: "main".into(),
                location: "s.py:6".into(),
            }),
            row(DebugRowKind::Header {
                title: "VARIABLES".into(),
                open: true,
            }),
            row(DebugRowKind::Variable {
                parent_ref: 1,
                reference: 0,
                expandable: false,
                expanded: false,
                name: "count".into(),
                value: "42".into(),
                type_name: "int".into(),
                evaluate_name: Some("self.count".into()),
            }),
        ];
        draw(&mut app, W, H);
        for code in [KeyCode::Tab, KeyCode::Down] {
            app.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
                .unwrap();
        }
        assert_eq!(app.run_debug.row_cursor, Some(3), "the keys reach `count`");
        shift_f10(&mut app);
        let keyed = wherever(&written(&app, "count"));
        assert!(keyed.contains("AddDebugWatch(\"self.count\")"), "{keyed}");
        let area = app.run_debug.last_area;
        let y = row_where(area, |y| app.run_debug.debug_row_at(y) == Some(3));
        assert_eq!(opened_at(&app).1, y + 1, "just below the row");
        app.context_menu = None;
        right_click(&mut app, area.x + 3, y);
        assert_eq!(keyed, wherever(&written(&app, "count")));
    }

    // 4. Search sidebar has no right-click menu: Shift+F10 opens nothing.
    {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.sidebar_view = SidebarView::Search;
        app.show_tree = true;
        app.focus_pane(Pane::Tree);
        draw(&mut app, W, H);
        shift_f10(&mut app);
        assert!(app.context_menu.is_none());
    }
}

/// #2739: Shift+F10 across bottom-panel tabs (Terminal, Captures, Problems)
/// opens the same menu as a right-click on the active pane or selected row.
#[test]
fn shift_f10_in_bottom_panel_tabs_matches_right_click() {
    // 1. Terminal: active pane's menu.
    {
        let (_tmp, mut app, _term) = app_with_terminal_panes(2);
        app.bottom_panel_tab = BottomPanelTab::Terminal;
        app.active_terminal = 1;
        app.focus_pane(Pane::Terminal);
        draw(&mut app, 160, 30);
        let area = app.terminals[1].last_area;
        let (clicked, keyed) = clicked_then_keyed(
            &mut app,
            area.x + area.width / 2,
            area.y + area.height / 2,
            "the active pane",
        );
        assert!(keyed.contains("RenameTerminal(1)"), "{keyed}");
        assert_eq!(keyed, clicked);
    }

    // 2. Captures: selected capture's menu just below its row.
    {
        let (_tmp, mut app) = captures_app();
        app.focus_pane(Pane::Terminal);
        app.captures.select_index(0);
        draw(&mut app, W, H);
        let r = app
            .captures
            .row_rect(0)
            .expect("the first capture is drawn");
        let (clicked, keyed) = clicked_then_keyed(&mut app, r.x + 2, r.y, "the selected capture");
        assert!(keyed.contains("AskNavigatorAboutCapture"), "{keyed}");
        assert_eq!(keyed, clicked);
        assert_eq!(
            app.captures.selected_entry().map(|c| c.message.as_str()),
            Some("Build failed")
        );
        assert_eq!(opened_at(&app).1, r.y + 1, "just below the row");
    }

    // 3. Problems: first shown problem's menu.
    {
        let (_tmp, mut app) = problems_app(
            &[(1, "`f1` is never used"), (2, "`f2` is never used")],
            false,
        );
        app.focus_pane(Pane::Terminal);
        draw(&mut app, W, H);
        let list = app.problems.last_area;
        let y = row_where(list, |y| app.problems.diagnostic_at(y).is_some());
        let (clicked, keyed) = clicked_then_keyed(&mut app, list.x + 30, y, "the first problem");
        assert!(keyed.contains("f1"), "{keyed}");
        assert_eq!(keyed, clicked);
    }
}


/// C/C++ 源码与头文件扩展名才提供 Open Assembly；非 C 文件扩展名排除。
/// 没有处于活动状态的 Cortex-M3 调试会话时，C 源码右键也不出现该项。
#[test]
fn open_assembly_menu_requires_c_source_and_active_m3_session() {
    use crate::app::right_click::is_c_source_file;
    for name in [
        "fw.c", "fw.h", "fw.cc", "fw.cpp", "fw.cxx", "fw.hh", "fw.hpp", "fw.hxx", "FW.C",
    ] {
        assert!(is_c_source_file(std::path::Path::new(name)), "{name}");
    }
    for name in ["fw.rs", "fw.py", "fw.s", "fw.c.s", "fw", "fw.txt"] {
        assert!(!is_c_source_file(std::path::Path::new(name)), "{name}");
    }

    let tmp = tempfile::tempdir().unwrap();
    let c = tmp.path().join("fw.c");
    std::fs::write(&c, "int inc(int x) { return x + 1; }\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&c).unwrap();
    app.focus_pane(Pane::Editor);
    draw(&mut app, W, H);
    let x = app.editor.last_inner.x + app.editor.last_gutter_width + 4;
    let y = app.editor.last_inner.y;
    right_click(&mut app, x, y);
    let has_open_assembly = app.context_menu.as_ref().is_some_and(|menu| {
        menu.items.iter().any(|entry| {
            matches!(entry, MenuEntry::Item { label, .. } if label.as_str() == "Open Assembly")
        })
    });
    assert!(
        !has_open_assembly,
        "没有活动 Cortex-M3 会话时 C 源码右键不应出现 Open Assembly"
    );
}
