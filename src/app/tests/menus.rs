//! Context menus and tooltips.

use super::*;

/// A context menu larger than the terminal renders clipped without panicking,
/// and hit-testing (`menu_item_at`) uses the clipped rect so clicks on a
/// shifted-up menu dispatch the visible row.
#[test]
fn context_menu_clamps_to_frame_and_hit_tests_clipped_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let items: Vec<(String, MenuAction)> = (0..30)
        .map(|i| (format!("item {i}"), MenuAction::Create(CreateKind::File)))
        .collect();
    app.context_menu = Some(ContextMenu::flat((2, 2), items, tmp.path().to_path_buf()));
    for (w, h) in [(80, 12), (12, 30), (8, 3)] {
        let backend = ratatui::backend::TestBackend::new(w, h);
        let mut term = ratatui::Terminal::new(backend).unwrap();
        term.draw(|f| app.render(f)).unwrap();
        let r = app.menu_rect().unwrap();
        assert!(r.width <= w && r.height <= h, "{r:?} in {w}x{h}");
    }

    // The 11 actions and two borders won't fit at y=6. Both drawing
    // and hit-testing should shift the menu up to y=3.
    app.last_frame_area = Rect {
        x: 0,
        y: 0,
        width: 60,
        height: 16,
    };
    let f = tmp.path().join("file.txt");
    std::fs::write(&f, "x").unwrap();
    let n = crate::widgets::file_tree::Node {
        path: f.clone(),
        depth: 1,
        is_dir: false,
        expanded: false,
        loaded: true,
        folded: 0,
        symlink: None,
    };
    let target = f.parent().unwrap().to_path_buf();
    let items = build_tree_context_menu_items(
        Some(&n),
        tmp.path(),
        std::slice::from_ref(&f),
        &target,
        None,
        None,
    );
    assert!(matches!(&items[9].1, MenuAction::SelectForCompare(_)));
    app.context_menu = Some(ContextMenu::flat((10, 6), items, target));
    // Visible "Select for Compare" row: clipped.y (3) + top border (1) + idx (9) = 13.
    let idx = app
        .menu_item_at(11, 13)
        .expect("hit must land inside the menu");
    assert_eq!(
        idx, 9,
        "click on visible row 13 must map to item 9 (Select for Compare)"
    );
}

/// Floating menus and tooltips coordinate with inline image overlays:
/// the terminal profile picker preserves the welcome logo, a menu over the
/// Kitty minimap raster evicts only while overlapping, a menu over the editor
/// image suppresses blitting only on no-z-layer protocols (iTerm2, not Kitty),
/// and a tooltip over the no-repo hero illustration repaints without clearing it.
#[test]
fn menus_and_tooltips_coordinate_with_inline_image_overlays() {
    use crate::iterm2_inline::InlineImageProtocol;

    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();

    // 1) Opening the terminal profile dropdown must NOT evict the welcome logo.
    app.overlays.welcome.mark_displayed();
    app.open_terminal_profile_picker(0);
    assert!(app.context_menu.is_some(), "the profile menu opens");
    assert!(
        !app.consume_welcome_image_clear(),
        "opening the profile menu must NOT evict the welcome logo"
    );
    app.context_menu = None;

    // 2) An open context menu over the Kitty minimap raster evicts it while
    // overlapping, restores it on close, and ignores a menu far from the strip.
    app.cell_pixel = Some((8, 16));
    app.inline_protocol = InlineImageProtocol::Kitty;
    app.editor.lines = (0..80).map(|i| format!("line {i}")).collect();
    let strip = Rect {
        x: 100,
        y: 1,
        width: 6,
        height: 40,
    };
    app.update_minimap_overlay(strip);
    assert!(app.minimap_image_payload().is_some(), "minimap must bake");
    let _ = app.consume_minimap_image_clear();
    app.mark_minimap_image_displayed();

    app.open_minimap_menu(102, 5);
    app.update_minimap_overlay(strip);
    assert!(
        app.minimap_image_payload().is_none(),
        "no re-emit while a menu covers the strip"
    );
    assert!(
        app.consume_minimap_image_clear(),
        "the placed minimap image must be evicted from the Kitty layer"
    );

    app.context_menu = None;
    app.update_minimap_overlay(strip);
    assert!(
        app.minimap_image_payload().is_some(),
        "the minimap comes back once the menu closes"
    );

    app.mark_minimap_image_displayed();
    app.open_minimap_menu(2, 5);
    app.update_minimap_overlay(strip);
    assert!(
        app.minimap_image_payload().is_some(),
        "a menu nowhere near the strip must leave the minimap alone"
    );
    assert!(
        !app.consume_minimap_image_clear(),
        "a distant menu must not arm the screen-wiping clear latch"
    );
    app.context_menu = None;

    // 3) An overlapping menu suppresses editor-image blits on iTerm2 (no z-layer)
    // but not on Kitty (images layer below text).
    let img = Rect::new(2, 2, 30, 15);
    assert!(
        !app.context_menu_covers_rect(img),
        "no menu open: nothing to suppress"
    );
    app.context_menu = Some(ContextMenu::flat(
        (4, 4),
        vec![(
            String::from("Rename"),
            MenuAction::Rename(tmp.path().into()),
        )],
        tmp.path().into(),
    ));
    app.inline_protocol = InlineImageProtocol::ITerm2;
    assert!(
        app.context_menu_covers_rect(img),
        "an overlapping menu must suppress the image on iTerm2"
    );
    app.inline_protocol = InlineImageProtocol::Kitty;
    assert!(
        !app.context_menu_covers_rect(img),
        "Kitty layers images below text; the menu already wins"
    );

    // 4) A tooltip overlapping the no-repo hero illustration repaints over it
    // without clearing the hero; in a repo there is no hero to overlay.
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.sidebar_view = SidebarView::SourceControl;
    app.cell_pixel = Some((8, 16));
    let backend = ratatui::backend::TestBackend::new(63, 50);
    let mut term = ratatui::Terminal::new(backend).unwrap();
    term.draw(|f| app.render(f)).unwrap();
    assert!(!app.source_control.status.in_repo, "tempdir is not a repo");
    let hero = app.source_control.last_hero_area;
    assert!(hero.width > 0 && hero.height > 0, "hero must be laid out");
    assert_eq!(
        app.active_sidebar_image_rect(),
        Some(hero),
        "the no-repo hero is the active sidebar illustration"
    );
    app.ui_tooltip = Some(crate::widgets::hover_popup::HoverPopup::new_compact(
        "Run and Debug".into(),
        (hero.x, hero.y),
    ));
    app.ui_tooltip_area = Some(hero);
    app.flush_no_repo_hero_overlay(&ratatui::buffer::Buffer::empty(app.last_frame_area));
    app.flush_tooltip_over_image();
    assert!(
        !app.consume_no_repo_hero_image_clear(),
        "the hero must NOT be hidden/cleared when a tooltip overlaps it"
    );
    app.source_control.status.in_repo = true;
    assert_eq!(
        app.active_sidebar_image_rect(),
        None,
        "a repo workspace shows no hero, so there is no image to overlay"
    );
}

/// A no-repo Source Control hero that was painted must arm a terminal clear
/// the moment the workspace becomes a repo (Initialize Repository): on
/// iTerm2 plain SGR repaints do not evict the cached OSC-1337 cells, so the
/// hero's blue ring stayed painted over the new commit box.
#[test]
fn leaving_the_no_repo_hero_requests_a_terminal_clear() {
    use crate::iterm2_inline::InlineImageProtocol;
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.sidebar_view = SidebarView::SourceControl;
    app.inline_protocol = InlineImageProtocol::ITerm2;
    app.cell_pixel = Some((8, 16));
    let backend = ratatui::backend::TestBackend::new(63, 50);
    let mut term = ratatui::Terminal::new(backend).unwrap();
    term.draw(|f| app.render(f)).unwrap();
    assert!(!app.source_control.status.in_repo, "tempdir is not a repo");
    let hero = app.source_control.last_hero_area;
    assert!(hero.width > 0 && hero.height > 0, "hero must be laid out");

    // The hero was painted on the terminal and is currently on screen.
    app.overlays
        .hero
        .set_test_state(Some("hero-osc".into()), None, true);

    // Entering a repo hides the hero; that transition must arm terminal.clear.
    app.source_control.status.in_repo = true;
    app.flush_no_repo_hero_overlay(&ratatui::buffer::Buffer::empty(app.last_frame_area));
    assert!(
        app.consume_no_repo_hero_image_clear(),
        "entering a repository must arm the clear that evicts the hero cells"
    );
    // Subsequent hidden frames do not keep clearing the screen.
    app.flush_no_repo_hero_overlay(&ratatui::buffer::Buffer::empty(app.last_frame_area));
    assert!(!app.consume_no_repo_hero_image_clear());
}

/// Right-clicking the editor gutter (glyph margin / line-number column)
/// opens the breakpoint context menu and toggles the breakpoint on the
/// CLICKED line, not the cursor line, mirroring VS Code's glyph-margin
/// menu. The cursor must not move.
#[test]
fn right_click_on_the_gutter_opens_the_breakpoint_menu_and_toggles_the_clicked_line() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("prog.py");
    std::fs::write(&f, "l1\nl2\nl3\nl4\nl5\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    let backend = ratatui::backend::TestBackend::new(100, 30);
    let mut term = ratatui::Terminal::new(backend).unwrap();
    term.draw(|frame| app.render(frame)).unwrap();

    // Glyph-margin column (left of text_x) on the 3rd content row => 1-based
    // line 3. Cursor stays on line 1 throughout.
    let gutter_col = app.editor.last_inner.x;
    let row = app.editor.last_inner.y + 2;
    assert_eq!(app.editor.cursor_row, 0, "precondition: cursor on line 1");

    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Right),
        gutter_col,
        row,
    ));
    let menu = app
        .context_menu
        .as_ref()
        .expect("a gutter right-click must open a context menu");
    let labels = menu_labels(&menu.items);
    assert!(
        labels.contains(&"Add Breakpoint"),
        "menu must offer Add Breakpoint when none exists; got {labels:?}"
    );
    assert!(
        labels.contains(&"Add Conditional Breakpoint\u{2026}"),
        "menu must offer Add Conditional Breakpoint; got {labels:?}"
    );

    // Select "Add Breakpoint" and commit it through the real menu key path.
    let idx = menu
        .items
        .iter()
        .position(|e| menu_label(e) == "Add Breakpoint")
        .unwrap();
    app.context_menu.as_mut().unwrap().selected = idx;
    app.handle_menu_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert!(
        app.context_menu.is_none(),
        "committing a menu item must close the menu"
    );
    assert_eq!(
        app.editor.breakpoint_lines(&f),
        [3u32],
        "the breakpoint must land on the clicked line (3), not the cursor line (1)"
    );
    assert_eq!(
        app.editor.cursor_row, 0,
        "the gutter click must not move the cursor"
    );

    // Right-clicking the same gutter line now offers Remove Breakpoint.
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Right),
        gutter_col,
        row,
    ));
    let labels = menu_labels(&app.context_menu.as_ref().unwrap().items);
    assert!(
        labels.contains(&"Remove Breakpoint"),
        "an existing breakpoint must offer Remove Breakpoint; got {labels:?}"
    );
}

/// #1117 fixture: `a.rs` open and drawn, `name` selected when `select`,
/// then a right-click on the word `value`.
fn editor_menu_1117(select: bool) -> (tempfile::TempDir, App) {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("a.rs");
    std::fs::write(&f, "let name = value;\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus_pane(Pane::Editor);
    if select {
        app.editor.cursor_col = 4;
        app.editor.start_selection_at_cursor();
        app.editor.cursor_col = 8;
        app.editor.extend_selection_to_cursor();
    }
    let buf = draw_buffer(&mut app, 100, 30);
    let (x, y) = (0..buf.area.height)
        .find_map(|y| {
            let row: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
            let at = row.find("let name = value;")?;
            Some((row[..at].chars().count() as u16 + 12, y))
        })
        .expect("the line is on screen");
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Right), x, y));
    (tmp, app)
}

fn run_menu_item_1117(app: &mut App, label: &str) {
    let menu = app.context_menu.take().expect("a context menu");
    let action = menu_action_of(&menu.items, label)
        .unwrap_or_else(|| panic!("no {label}: {:?}", menu_labels(&menu.items)))
        .clone();
    app.dispatch_menu_action(action, menu.target_dir.clone());
}

/// #1117: the editor right-click menu offers Cut, Copy, Paste and Command
/// Palette when text is selected, omits Cut/Copy without a selection while
/// keeping symbol actions and Paste, and in a rendered Markdown preview offers
/// only Copy for a rendered drag selection (ignoring any hidden source
/// selection and never offering Cut/Paste).
#[test]
fn editor_context_menu_clipboard_and_palette_actions() {
    // 1) Source buffer with selection: Find in Files, Show Definition and
    // Go to Definition lead the menu; Cut, Copy, Paste and Command Palette
    // close it.
    let (_tmp, mut app) = editor_menu_1117(true);
    let labels: Vec<String> = menu_labels(&app.context_menu.as_ref().unwrap().items)
        .into_iter()
        .map(str::to_string)
        .collect();
    assert_eq!(
        labels
            .iter()
            .take(3)
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["Find in Files", "Show Definition", "Go to Definition"],
        "{labels:?}"
    );
    let tail: Vec<&str> = labels
        .iter()
        .rev()
        .take(5)
        .rev()
        .map(String::as_str)
        .collect();
    assert_eq!(
        tail,
        ["Copy", "Paste", "Select All", "---", "Command Palette"],
        "{labels:?}"
    );
    assert!(labels.contains(&String::from("Cut")), "{labels:?}");
    run_menu_item_1117(&mut app, "Copy");
    assert_eq!(app.status, "Copied 4 chars to clipboard");
    assert_eq!(app.editor.lines[0], "let name = value;");

    let (_tmp, mut app) = editor_menu_1117(true);
    run_menu_item_1117(&mut app, "Cut");
    assert_eq!(app.editor.lines[0], "let  = value;");
    assert_eq!(app.status, "Cut 4 chars to clipboard");

    let (_tmp, mut app) = editor_menu_1117(true);
    app.clipboard_reader = || Some(String::from("label"));
    run_menu_item_1117(&mut app, "Paste");
    assert_eq!(app.editor.lines[0], "let label = value;");

    // 2) Source buffer without selection: Find in Files (word at the click),
    // Show Definition, Go to Definition and Paste, no Cut/Copy.
    let (_tmp, mut app) = editor_menu_1117(false);
    let labels = menu_labels(&app.context_menu.as_ref().unwrap().items);
    assert_eq!(labels.first(), Some(&"Find in Files"), "{labels:?}");
    assert_eq!(labels.get(1), Some(&"Show Definition"), "{labels:?}");
    assert_eq!(labels.get(2), Some(&"Go to Definition"), "{labels:?}");
    assert!(labels.contains(&"Paste"), "{labels:?}");
    assert!(
        !labels.contains(&"Cut") && !labels.contains(&"Copy"),
        "{labels:?}"
    );
    run_menu_item_1117(&mut app, "Command Palette");
    assert!(app.command_palette.is_some());

    let (_tmp, mut selected) = editor_menu_1117(false);
    run_menu_item_1117(&mut selected, "Select All");
    assert!(
        selected
            .editor
            .selection_text()
            .starts_with("let name = value;")
    );

    // 3) Rendered Markdown preview: source selection yields no clipboard items;
    // dragging over rendered text offers only Copy and leaves source untouched.
    let tmp = tempfile::tempdir().unwrap();
    let md = tmp.path().join("doc.md");
    std::fs::write(&md, "# Heading\n\nSome rendered body text here.\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&md).unwrap();
    app.focus_pane(Pane::Editor);
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    term.draw(|frame| app.render(frame)).unwrap();
    app.editor.cursor_row = 2;
    app.editor.cursor_col = 0;
    app.editor.start_selection_at_cursor();
    app.editor.cursor_col = 4;
    app.editor.extend_selection_to_cursor();
    app.toggle_markdown_preview();
    assert!(app.editor.markdown_preview.is_some());
    term.draw(|frame| app.render(frame)).unwrap();
    let (area, row, text) = {
        let md = app.editor.markdown_preview.as_ref().unwrap();
        let (i, t) = md
            .rows
            .iter()
            .enumerate()
            .map(|(i, cells)| (i as u16, cells.concat()))
            .find(|(_, r)| r.contains("rendered body"))
            .expect("the body text is rendered");
        (md.last_area, i, t)
    };
    let (x, y) = (area.x + text.find("rendered").unwrap() as u16, area.y + row);
    let clipboard_items = |app: &App| -> Vec<String> {
        menu_labels(&app.context_menu.as_ref().expect("a context menu").items)
            .into_iter()
            .filter(|l| ["Cut", "Copy", "Paste"].contains(l))
            .map(str::to_string)
            .collect()
    };

    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Right), x, y));
    assert!(
        clipboard_items(&app).is_empty(),
        "{:?}",
        clipboard_items(&app)
    );
    app.context_menu = None;

    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), x, y));
    app.handle_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), x + 7, y));
    app.handle_mouse(mouse(MouseEventKind::Up(MouseButton::Left), x + 7, y));
    app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Right), x, y));
    assert_eq!(clipboard_items(&app), ["Copy"]);
    run_menu_item_1117(&mut app, "Copy");
    assert_eq!(app.status, "Copied 8 chars to clipboard");
    assert_eq!(app.editor.lines[2], "Some rendered body text here.");
}

/// Alt+J / Alt+K move an open context menu's highlight down / up like the
/// arrows, skip separators and headers, and stop at the ends without closing
/// the menu. Both reach the menu through the normal key router.
#[test]
fn alt_j_and_alt_k_navigate_the_open_context_menu() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let mut menu = ContextMenu::flat(
        (2, 2),
        vec![
            (String::from("First"), MenuAction::AddWorkspaceFolder),
            (
                String::from("Second"),
                MenuAction::SelectForCompare(tmp.path().to_path_buf()),
            ),
        ],
        tmp.path().to_path_buf(),
    );
    menu.items.insert(1, MenuEntry::Separator);
    menu.items.insert(2, MenuEntry::header("Group"));
    app.context_menu = Some(menu);

    let selected = |app: &App| app.context_menu.as_ref().unwrap().selected;
    let press = |app: &mut App, c, mods| {
        app.handle_key(key(KeyCode::Char(c), mods)).unwrap();
    };
    assert_eq!(selected(&app), 0);
    press(&mut app, 'j', KeyModifiers::ALT);
    assert_eq!(selected(&app), 3, "Alt+J skips the separator and header");
    press(&mut app, 'j', KeyModifiers::ALT);
    assert_eq!(selected(&app), 3, "Alt+J stops at the last row");
    press(&mut app, 'k', KeyModifiers::ALT);
    assert_eq!(selected(&app), 0, "Alt+K skips back over both");
    press(&mut app, 'k', KeyModifiers::ALT);
    assert_eq!(selected(&app), 0, "Alt+K stops at the first row");
    assert!(app.context_menu.is_some(), "navigation never closes it");

    // A shifted Alt+J is not the chord, and leaves the menu alone.
    press(&mut app, 'j', KeyModifiers::ALT | KeyModifiers::SHIFT);
    assert_eq!(selected(&app), 0);
}

/// Alt+N / Alt+P wrap an open context menu's highlight from the last
/// selectable row to the first and from the first back to the last, skipping
/// dividers and headers at both ends, in the top level and in an open submenu.
#[test]
fn alt_n_and_alt_p_wrap_the_open_context_menu() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let mut menu = ContextMenu::flat(
        (2, 2),
        vec![
            (String::from("First"), MenuAction::AddWorkspaceFolder),
            (
                String::from("Second"),
                MenuAction::SelectForCompare(tmp.path().to_path_buf()),
            ),
        ],
        tmp.path().to_path_buf(),
    );
    menu.items.insert(1, MenuEntry::Separator);
    menu.items.insert(2, MenuEntry::header("Group"));
    app.context_menu = Some(menu);

    let selected = |app: &App| app.context_menu.as_ref().unwrap().selected;
    let press = |app: &mut App, c, mods| {
        app.handle_key(key(KeyCode::Char(c), mods)).unwrap();
    };
    assert_eq!(selected(&app), 0);
    press(&mut app, 'p', KeyModifiers::ALT);
    assert_eq!(
        selected(&app),
        3,
        "Alt+P wraps from the first row to the last, skipping the separator and header"
    );
    press(&mut app, 'n', KeyModifiers::ALT);
    assert_eq!(
        selected(&app),
        0,
        "Alt+N wraps from the last row to the first, skipping the header and separator"
    );
    assert!(app.context_menu.is_some(), "navigation never closes it");

    // The active level is the open submenu; wrapping stays inside it.
    let mut menu = ContextMenu::flat((2, 2), vec![], tmp.path().to_path_buf());
    menu.items.push(MenuEntry::Submenu {
        label: String::from("More"),
        items: vec![
            MenuEntry::item("Alpha", MenuAction::AddWorkspaceFolder),
            MenuEntry::Separator,
            MenuEntry::item("Beta", MenuAction::AddWorkspaceFolder),
        ],
    });
    menu.open_submenu = Some(0);
    menu.submenu_selected = 0;
    app.context_menu = Some(menu);
    let sub_selected = |app: &App| app.context_menu.as_ref().unwrap().submenu_selected;
    assert_eq!(sub_selected(&app), 0);
    press(&mut app, 'p', KeyModifiers::ALT);
    assert_eq!(sub_selected(&app), 2, "Alt+P wraps inside the submenu");
    press(&mut app, 'n', KeyModifiers::ALT);
    assert_eq!(sub_selected(&app), 0, "Alt+N wraps inside the submenu");
}

/// The shortcut a right-click menu labels on its bottom edge is Alt+M,
/// written with the Mac's Option glyph on macOS like the rows' hints.
#[test]
fn context_menu_shortcut_hint_reads_alt_m_on_linux_and_option_m_on_a_mac() {
    assert_eq!(context_menu_shortcut_hint(false), "Alt+M");
    assert_eq!(context_menu_shortcut_hint(true), "\u{2325}M");
}

/// The editor right-click Show Definition row advertises Alt+D by default,
/// and follows a user's own Show or Focus Hover chord when one is bound (the
/// row and Alt+D are the same hover action).
#[test]
fn show_definition_menu_row_advertises_alt_d_or_the_user_s_hover_chord() {
    let none = crate::keymap::Keymap::from_json("[]");
    let expected = if cfg!(target_os = "macos") {
        "⌥D"
    } else {
        "Alt+D"
    };
    let action = MenuAction::ShowDefinitionAt { row: 0, col: 0 };
    assert_eq!(menu_hint(&action, &none).as_deref(), Some(expected));
    let bound = crate::keymap::Keymap::from_json(r#"[{"key": "alt+i", "command": "show_hover"}]"#);
    assert_eq!(menu_hint(&action, &bound).as_deref(), Some("alt+i"));
}

/// #2643: the status bar's indentation menu shows the chords that run its
/// Convert Indentation rows, spelled as the palette spells them: the Mac's
/// glyphs there, `Ctrl+Alt+Shift` elsewhere. The rows showed none.
#[test]
fn the_convert_indentation_rows_show_the_chords_that_run_them() {
    use crate::command_registry::{Command, hint_for_platform};
    for (to_spaces, command, glyphs) in [
        (true, Command::IndentationToSpaces, "⌥⇧⌘S"),
        (false, Command::IndentationToTabs, "⌥⇧⌘T"),
    ] {
        let row = MenuAction::ConvertIndentation(to_spaces);
        assert_eq!(platform_shortcut_for(&row, true).as_deref(), Some(glyphs));
        assert_eq!(
            platform_shortcut_for(&row, false).as_deref(),
            Some(hint_for_platform(command.keybinding_hint(), false).as_ref()),
            "{command:?}"
        );
    }
}

/// An empty user menu reports so without opening, while a populated one opens
/// as a drop-down over the editor, lists its rows and runs the chosen command
/// through the real menu key path.
#[test]
fn the_user_menu_opens_as_a_drop_down_and_runs_the_chosen_command() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("a.txt");
    std::fs::write(&f, "one\ntwo\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open(&f).unwrap();

    app.open_user_menu_with(crate::user_menu::UserMenu::from_json("[]"));
    assert!(app.context_menu.is_none());
    assert!(app.status.contains("User menu is empty"), "{}", app.status);

    app.open_user_menu_with(crate::user_menu::UserMenu::from_json(
        r#"[{"command":"fold_all","label":"Fold it"},{"command":"select_all"}]"#,
    ));
    let menu = app.context_menu.as_ref().expect("the user menu opened");
    assert_eq!(menu_labels(&menu.items), ["Fold it", "Select All"]);
    app.context_menu.as_mut().unwrap().selected = 1;
    app.handle_menu_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(app.context_menu.is_none());
    assert!(app.editor.selection.is_some(), "Select All ran");
}

/// #1025: an editor context menu or references location picker is dismissed
/// when opening Quick Open / Command Palette, switching tabs, or moving focus
/// to another pane; typing into an intentionally open menu explains how to
/// close it; and dismissing a collapsed terminal strip's menu with Esc never
/// leaves focus stranded on the collapsed strip.
#[test]
fn context_menu_and_location_picker_dismiss_on_overlay_switch_or_pane_change() {
    let tmp = tempfile::tempdir().unwrap();
    let index = tmp.path().join("index.ts");
    let cart = tmp.path().join("cart.ts");
    std::fs::write(&index, "export const a = 1;\n").unwrap();
    std::fs::write(&cart, "export const b = 2;\n").unwrap();

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&index).unwrap();
    app.focus_pane(Pane::Editor);
    let _ = draw_buffer(&mut app, 120, 40);

    // 1) References location picker dismissed by Ctrl+P; typing reaches new file.
    app.open_location_picker(
        vec![(index.clone(), 0, 0), (cart.clone(), 0, 0)],
        "references",
    );
    assert!(app.context_menu.is_some(), "location picker opened");
    app.open_file_finder();
    assert!(
        app.context_menu.is_none(),
        "opening Quick Open must dismiss the location picker"
    );
    app.close_file_finder();
    app.editor.open_pinned(&cart).unwrap();
    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.editor.lines[0].starts_with('x'),
        "keystrokes must reach cart.ts after switching: {:?}",
        app.editor.lines
    );

    // 2) Editor right-click menu tied to its buffer: switching tabs directly
    // automatically dismisses it before the next keystroke or render.
    app.open_text_menu(0, 0, (4, 4));
    assert!(app.context_menu.is_some(), "text menu opened");
    app.editor.open_pinned(&index).unwrap();
    app.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.context_menu.is_none(),
        "switching editor tabs must dismiss a stale editor context menu"
    );
    assert!(
        app.editor.lines[0].starts_with('z'),
        "keystroke must reach index.ts instead of being swallowed: {:?}",
        app.editor.lines
    );

    // 3) Focusing another pane dismisses an open context menu.
    app.open_text_menu(0, 0, (4, 4));
    assert!(app.context_menu.is_some());
    app.focus_pane(Pane::Tree);
    assert!(
        app.context_menu.is_none(),
        "moving focus to another pane must dismiss the context menu"
    );

    // 4) Typing a printable char into an intentionally open menu explains
    // why the key did not reach the editor.
    app.focus_pane(Pane::Editor);
    app.open_text_menu(0, 0, (4, 4));
    app.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.context_menu.is_some(),
        "menu stays open until Esc or selection"
    );
    assert!(
        app.status.contains("Esc to close"),
        "swallowed typing should explain menu focus: {}",
        app.status
    );

    // 5) Dismissing a collapsed terminal strip's right-click menu through Esc
    // never leaves focus on the collapsed strip.
    let (_tmp, mut app, mut term) = app_with_terminal_panes(3);
    app.toggle_terminal_collapse(1);
    term.draw(|f| app.render(f)).unwrap();
    let strip = app.panel_hits.collapsed_strips[1];
    assert_eq!(strip.width, 1, "precondition: the strip is painted");
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Right),
        strip.x,
        strip.y + 1,
    ));
    assert!(
        app.context_menu.is_some(),
        "precondition: the strip right-click opened the pane menu"
    );
    app.handle_menu_key(key(KeyCode::Esc, KeyModifiers::NONE));
    assert!(
        app.context_menu.is_none(),
        "Esc must actually close the menu"
    );
    assert!(
        !app.terminals[app.active_terminal].collapsed,
        "dismissing a strip's menu must not leave focus on the strip"
    );
}

/// 菜单项标签超过内容宽度上限时折成多行：菜单宽度受限、续行仍命中同一
/// 条目，键盘上下键一次跨过整个多行项；菜单被滚动时选中的多行项完整可见。
#[test]
fn long_menu_item_wraps_to_multiple_lines() {
    use crossterm::event::{MouseButton, MouseEventKind};

    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let dir = tmp.path().to_path_buf();
    let long_label = String::from(
        "Show Only This Commit's Branch (feature/alpha-super-long-branch-name, \
         feature/beta-another-long-branch-name, release/2026-q4-hotfix-branch-name, \
         topic/long-review-branch-name, upstream/main)",
    );
    let mut items: Vec<(String, MenuAction)> = (0..4)
        .map(|i| (format!("top {i}"), MenuAction::ToggleMinimap))
        .collect();
    items.push((long_label.clone(), MenuAction::ToggleMinimap));
    for i in 0..4 {
        items.push((format!("tail {i}"), MenuAction::ToggleMinimap));
    }
    let mut menu = ContextMenu::flat((40, 8), items, dir);
    menu.selected = 4;
    app.context_menu = Some(menu);
    let screen = draw_screen(&mut app, 120, 40);
    let rect = app.menu_rect().expect("多行菜单应有矩形");
    assert!(
        rect.width <= 52,
        "菜单内容宽度应限制在 48 + 4 内：{}",
        rect.width
    );
    let lines: Vec<&str> = screen.lines().collect();
    let title_y = lines
        .iter()
        .position(|line| line.contains("Show Only This Commit's Branch"))
        .unwrap_or_else(|| panic!("屏幕上应有菜单项标题：\n{screen}"));
    let tail_y = lines
        .iter()
        .position(|line| line.contains("upstream/main)"))
        .unwrap_or_else(|| panic!("折行后最后一项应完整可见：\n{screen}"));
    assert!(tail_y > title_y, "长分支列表应折到后续行：\n{screen}");
    for part in [
        "feature/alpha-super-long-branch-name",
        "feature/beta-another-long-branch-name",
        "release/2026-q4-hotfix-branch-name",
        "topic/long-review-branch-name",
        "upstream/main)",
    ] {
        assert!(screen.contains(part), "折行后不应丢失 {part}：\n{screen}");
    }
    assert_eq!(
        app.menu_item_at(rect.x + 2, title_y as u16),
        Some(4),
        "多行项首行应命中该条目"
    );
    assert_eq!(
        app.menu_item_at(rect.x + 2, tail_y as u16),
        Some(4),
        "多行项续行也应命中同一条目"
    );

    // 上下键把折行块视作一个条目，一次跨过全部续行。
    let selected = |app: &App| app.context_menu.as_ref().unwrap().selected;
    app.handle_menu_key(key(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(selected(&app), 5, "Down 应一次跨过多行项");
    app.handle_menu_key(key(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(selected(&app), 4, "Up 应回到多行项");

    // 点击续行执行该项并关闭菜单。
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        rect.x + 2,
        tail_y as u16,
    ));
    assert!(app.context_menu.is_none(), "点击多行项续行应执行并关闭菜单");

    // 小终端里菜单超过屏高：选中被压在下面的多行项时，滚动保持整个
    // 多行块可见，且末行仍命中同一项。
    let tmp2 = tempfile::tempdir().unwrap();
    let mut app2 = App::new(tmp2.path().to_path_buf()).unwrap();
    // 无 surfaces 的主题走枚举面板渲染路径（render_menu_panel），
    // 默认主题走卡片渲染路径（render_menu_card），两条都要能折行。
    app2.theme = crate::theme::Theme::BLACK;
    let mut items2: Vec<(String, MenuAction)> = (0..8)
        .map(|i| (format!("top {i}"), MenuAction::ToggleMinimap))
        .collect();
    items2.push((long_label, MenuAction::ToggleMinimap));
    for i in 0..4 {
        items2.push((format!("tail {i}"), MenuAction::ToggleMinimap));
    }
    let mut menu2 = ContextMenu::flat((40, 8), items2, tmp2.path().to_path_buf());
    menu2.selected = 8;
    app2.context_menu = Some(menu2);
    let screen2 = draw_screen(&mut app2, 120, 12);
    let rect2 = app2.menu_rect().expect("小终端菜单应有矩形");
    assert!(rect2.height <= 12);
    let block_rows: Vec<u16> = (rect2.y + 1..rect2.y + rect2.height - 1)
        .filter(|&y| app2.menu_item_at(rect2.x + 2, y) == Some(8))
        .collect();
    assert!(
        block_rows.len() >= 4,
        "滚动后选中的多行项应完整可见（连续命中同一项）：\n{screen2}"
    );
    let tail_y2 = screen2
        .lines()
        .position(|line| line.contains("upstream/main)"))
        .unwrap_or_else(|| panic!("滚动后多行项末行应可见：\n{screen2}")) as u16;
    assert_eq!(
        app2.menu_item_at(rect2.x + 2, tail_y2),
        Some(8),
        "滚动后多行项末行仍应命中该条目"
    );
}
