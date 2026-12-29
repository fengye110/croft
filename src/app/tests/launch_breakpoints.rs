//! `launch.json` `"breakpoints"`：解析到编辑器断点/函数断点，以及错误提示。

use super::*;
use crate::dap::configs::{ResolvedConfig, SubstCtx, discover_configs, resolve};
use std::path::Path;

fn board_source() -> String {
    [
        "int helper(void);",  // 1
        "void other(void) {", // 2
        "    helper();",      // 3
        "}",                  // 4
        "",                   // 5
        "int fun1(int x) {",  // 6：函数名行
        "    int a = x;",     // 7
        "    a += 1;",        // 8
        "    a += 2;",        // 9
        "    a += 3;",        // 10
        "    a += 4;",        // 11
        "    a += 5;",        // 12
        "    a += 6;",        // 13
        "    a += 7;",        // 14
        "    a += 8;",        // 15
        "    return a;",      // 16
        "}",                  // 17
    ]
    .join("\n")
        + "\n"
}

fn device_source() -> String {
    [
        "void worker(void) {", // 1
        "    int a = 0;",      // 2
        "    a += 1;",         // 3
        "    a += 2;",         // 4
        "    a += 3;",         // 5
        "    a += 4;",         // 6
        "}",                   // 7
    ]
    .join("\n")
        + "\n"
}

fn resolved_config(ws: &Path, breakpoints: &[&str]) -> ResolvedConfig {
    std::fs::create_dir_all(ws.join(".croft")).unwrap();
    let launch = serde_json::json!({
        "version": "0.2.0",
        "configurations": [{
            "name": "Launch breakpoints",
            "type": "python",
            "request": "launch",
            "program": "main.py",
            "breakpoints": breakpoints,
        }]
    });
    std::fs::write(ws.join(".croft/launch.json"), launch.to_string()).unwrap();
    let cfg = discover_configs(ws).into_iter().next().expect("one config");
    let ctx = SubstCtx {
        workspace_folder: ws.to_path_buf(),
        file: None,
        inputs: Default::default(),
        folders: Vec::new(),
    };
    resolve(&cfg, &ctx).expect("resolves")
}

/// 调试控制台中的配置断点应用结果（notes 与 warnings）直接显示内容本身，
/// 不再加 `config "<配置名>": ` 前缀，避免长配置名挤占面板宽度。
#[test]
fn launch_console_breakpoint_messages_omit_config_name_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path();
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("src/board.c"), board_source()).unwrap();
    std::fs::write(ws.join("app"), "#!/bin/sh\n").unwrap();
    std::fs::create_dir_all(ws.join(".croft")).unwrap();
    let launch = serde_json::json!({
        "version": "0.2.0",
        "configurations": [{
            "name": "N20 Cortex-M3 (arm-none-eabi-gdb)",
            "type": "x86_64-gdb",
            "request": "launch",
            "program": "${workspaceFolder}/app",
            "breakpoints": ["main", "board.c:3", "missing.c:9"],
        }]
    });
    std::fs::write(ws.join(".croft/launch.json"), launch.to_string()).unwrap();
    let cfg = discover_configs(ws).into_iter().next().expect("one config");
    let ctx = SubstCtx {
        workspace_folder: ws.to_path_buf(),
        file: None,
        inputs: Default::default(),
        folders: Vec::new(),
    };
    let rc = resolve(&cfg, &ctx).expect("resolves");
    let mut app = App::new(ws.to_path_buf()).unwrap();
    app.launch_resolved_config(rc);

    let lines: Vec<&str> = app.debug.console.iter().map(|l| l.text.as_str()).collect();
    assert!(
        lines.iter().any(|l| *l == "function breakpoint main"),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|l| *l == "breakpoint board.c:3"),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("missing.c") && l.contains("file not found")),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|l| l.starts_with("config \"")),
        "断点提示不应带冗长的 config 配置名前缀: {lines:?}"
    );
    app.debug_stop();
}

#[test]
fn launch_breakpoints_apply_all_forms_to_editor_and_function_breakpoints() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path();
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::create_dir_all(ws.join("lib")).unwrap();
    std::fs::write(ws.join("src/board.c"), board_source()).unwrap();
    std::fs::write(ws.join("lib/device.c"), device_source()).unwrap();

    let rc = resolved_config(
        ws,
        &[
            "main",
            "board.c:3",
            "board.c:fun1",
            "fun1():11",
            "fun1:12",
            "device.c:worker",
            "worker():4",
            "board.c:fun1():2",
        ],
    );
    let mut app = App::new(ws.to_path_buf()).unwrap();
    let (warnings, notes) = app.apply_launch_breakpoints(&rc);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(app.function_breakpoints, vec![String::from("main")]);
    assert!(
        notes.iter().any(|n| n == "function breakpoint main"),
        "{notes:?}"
    );
    assert!(
        notes.iter().any(|n| n == "breakpoint board.c:3"),
        "{notes:?}"
    );

    let board = std::fs::canonicalize(ws.join("src/board.c")).unwrap();
    let device = std::fs::canonicalize(ws.join("lib/device.c")).unwrap();
    assert_eq!(
        app.editor
            .breakpoints
            .get(&board)
            .map(|lines| lines.iter().copied().collect::<Vec<_>>()),
        Some(vec![3, 6, 7, 16, 17]),
        "board.c：文件:行、文件:函数、fun1():11 / fun1:12（名称行算第1行）与文件:函数:相对行"
    );
    assert_eq!(
        app.editor
            .breakpoints
            .get(&device)
            .map(|lines| lines.iter().copied().collect::<Vec<_>>()),
        Some(vec![1, 4]),
        "device.c：未打开的源码文件通过工作区查找，worker():4 为第 4 行"
    );
    let labels: Vec<String> = app
        .breakpoint_items()
        .into_iter()
        .map(|item| item.label)
        .collect();
    assert!(labels.contains(&String::from("board.c:16")), "{labels:?}");
    assert!(labels.contains(&String::from("device.c:4")), "{labels:?}");
    let function_items: Vec<_> = app
        .breakpoint_items()
        .into_iter()
        .filter(|item| item.function.as_deref() == Some("main"))
        .collect();
    assert_eq!(function_items.len(), 1, "函数断点应出现在 BREAKPOINTS 列表");
    assert_eq!(function_items[0].label, "main");

    // 重复应用保持幂等，不重复添加断点或函数断点。
    let (warnings, notes) = app.apply_launch_breakpoints(&rc);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(
        notes.iter().any(|n| n == "function breakpoint main"),
        "重复应用时仍报告配置断点: {notes:?}"
    );
    assert!(
        notes.iter().any(|n| n == "breakpoint board.c:3"),
        "重复应用时仍报告配置断点: {notes:?}"
    );
    assert_eq!(app.function_breakpoints, vec![String::from("main")]);
    assert_eq!(app.editor.breakpoints[&board].len(), 5);
    assert_eq!(app.editor.breakpoints[&device].len(), 2);
}

#[test]
fn launch_breakpoints_resolve_direct_root_file_and_relative_subpath() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path();
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("top.c"), "void top(void) {\n    int x = 1;\n}\n").unwrap();
    std::fs::write(ws.join("src/board.c"), board_source()).unwrap();

    let rc = resolved_config(ws, &["top.c:2", "src/board.c:3"]);
    let mut app = App::new(ws.to_path_buf()).unwrap();
    let (warnings, _notes) = app.apply_launch_breakpoints(&rc);
    assert!(warnings.is_empty(), "{warnings:?}");
    let top = std::fs::canonicalize(ws.join("top.c")).unwrap();
    let board = std::fs::canonicalize(ws.join("src/board.c")).unwrap();
    assert_eq!(
        app.editor
            .breakpoints
            .get(&top)
            .map(|lines| lines.iter().copied().collect::<Vec<_>>()),
        Some(vec![2]),
        "工作区根目录文件直接存在，不扫描工作区"
    );
    assert_eq!(
        app.editor
            .breakpoints
            .get(&board)
            .map(|lines| lines.iter().copied().collect::<Vec<_>>()),
        Some(vec![3]),
        "相对子路径 src/board.c 匹配工作区文件后缀"
    );
}

#[test]
fn launch_breakpoints_push_functions_to_existing_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path();
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("src/board.c"), board_source()).unwrap();
    let rc = resolved_config(ws, &["main", "board.c:3", "board.c:fun1"]);
    let mut app = App::new(ws.to_path_buf()).unwrap();
    app.adopt_debug_session("stub", stub_member(false), LaunchSlot::Replace);
    let (warnings, _notes) = app.apply_launch_breakpoints(&rc);
    assert!(warnings.is_empty(), "{warnings:?}");
    let session = app.debug.sessions.focused().unwrap();
    assert_eq!(session.function_breakpoints, vec![String::from("main")]);
    assert!(
        app.editor
            .breakpoints
            .values()
            .flatten()
            .any(|&line| line == 3)
    );
    assert!(
        app.editor
            .breakpoints
            .values()
            .flatten()
            .any(|&line| line == 6)
    );
    app.debug_stop();
}

#[test]
fn function_breakpoint_list_rows_open_definition_and_remove() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path();
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("src/board.c"), board_source()).unwrap();
    let rc = resolved_config(ws, &["main", "fun1"]);
    let mut app = App::new(ws.to_path_buf()).unwrap();
    let (warnings, notes) = app.apply_launch_breakpoints(&rc);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(
        notes.iter().any(|n| n == "function breakpoint fun1"),
        "{notes:?}"
    );
    let items = app.breakpoint_items();
    let idx = items
        .iter()
        .position(|item| item.function.as_deref() == Some("fun1"))
        .expect("fun1 出现在 BREAKPOINTS 列表");
    assert_eq!(items[idx].label, "fun1");
    assert_eq!(app.run_debug.breakpoints, items, "函数断点同步进面板列表");

    // 点击函数断点行：跳到工作区里 fun1 的函数名行（board.c 第 6 行）。
    app.breakpoint_list_click(idx, false);
    let board = std::fs::canonicalize(ws.join("src/board.c")).unwrap();
    assert_eq!(app.editor.path.as_deref(), Some(board.as_path()));
    assert_eq!(app.editor.cursor_row + 1, 6);
    assert!(
        !app.status.contains("Could not"),
        "点击函数断点不应报找不到: {}",
        app.status
    );

    // 点击 ✕：只移除该函数断点并刷新列表。
    app.breakpoint_list_click(idx, true);
    assert_eq!(app.function_breakpoints, [String::from("main")]);
    assert_eq!(app.status, "Function breakpoint removed: fun1");
    assert!(
        app.run_debug
            .breakpoints
            .iter()
            .all(|item| item.function.as_deref() != Some("fun1")),
        "{:?}",
        app.run_debug.breakpoints
    );
}

#[test]
fn launch_breakpoints_prefer_open_tab_from_non_focused_split_group() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path();
    std::fs::create_dir_all(ws.join("a")).unwrap();
    std::fs::create_dir_all(ws.join("b")).unwrap();
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("a/dup.c"), "int pick(void) {\n    return 1;\n}\n").unwrap();
    std::fs::write(
        ws.join("b/dup.c"),
        "// preferred in the inactive split\nint pick(void) {\n    return 2;\n}\n",
    )
    .unwrap();
    std::fs::write(
        ws.join("src/other.c"),
        "int other(void) {\n    return 0;\n}\n",
    )
    .unwrap();

    let a = ws.join("a/dup.c");
    let b = ws.join("b/dup.c");
    let other = ws.join("src/other.c");
    let mut app = App::new(ws.to_path_buf()).unwrap();
    app.editor.open_preview(&b).unwrap();
    app.split_editor();
    // 聚焦的新组打开不含 pick 的 other.c（替换预览），非聚焦的旧组仍开着 b/dup.c。
    app.editor.open_preview(&other).unwrap();
    let opened = app.open_tab_paths();
    assert!(
        opened.contains(&b),
        "非聚焦分裂组里的 b/dup.c 也算已打开: {opened:?}"
    );
    assert!(
        !app.editor
            .iter_tabs()
            .filter_map(|t| t.path.clone())
            .any(|p| p == b),
        "聚焦组不应含 b/dup.c"
    );

    let rc = resolved_config(ws, &["pick():2"]);
    let (warnings, _notes) = app.apply_launch_breakpoints(&rc);
    assert!(warnings.is_empty(), "{warnings:?}");
    let b = std::fs::canonicalize(b).unwrap();
    let a = std::fs::canonicalize(a).unwrap();
    assert_eq!(
        app.editor
            .breakpoints
            .get(&b)
            .map(|lines| lines.iter().copied().collect::<Vec<_>>()),
        Some(vec![3]),
        "应优先非聚焦组里已打开的 b/dup.c"
    );
    assert!(
        app.editor.breakpoints.get(&a).is_none(),
        "不应回退到工作区排序靠前的 a/dup.c"
    );
}

#[test]
fn launch_breakpoints_prefer_open_tab_and_warn_on_unresolved_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path();
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::create_dir_all(ws.join("a")).unwrap();
    std::fs::create_dir_all(ws.join("b")).unwrap();
    std::fs::write(ws.join("src/board.c"), board_source()).unwrap();
    std::fs::write(ws.join("a/dup.c"), "int pick(void) {\n    return 1;\n}\n").unwrap();
    std::fs::write(
        ws.join("b/dup.c"),
        "// preferred tab\nint pick(void) {\n    return 1;\n}\n",
    )
    .unwrap();

    let mut app = App::new(ws.to_path_buf()).unwrap();
    let preferred = ws.join("b/dup.c");
    app.editor.open_pinned(&preferred).unwrap();
    let rc = resolved_config(ws, &["pick():2"]);
    let (warnings, _notes) = app.apply_launch_breakpoints(&rc);
    assert!(warnings.is_empty(), "{warnings:?}");
    let b = std::fs::canonicalize(&preferred).unwrap();
    assert_eq!(
        app.editor
            .breakpoints
            .get(&b)
            .map(|lines| lines.iter().copied().collect::<Vec<_>>()),
        Some(vec![3]),
        "无文件限定的函数应在已打开的 b/dup.c 中定位"
    );
    let a = std::fs::canonicalize(ws.join("a/dup.c")).unwrap();
    assert!(
        app.editor.breakpoints.get(&a).is_none(),
        "不应回退到排序靠前的 a/dup.c"
    );

    let rc = resolved_config(
        ws,
        &[
            "board.c:missing",
            "nope():2",
            "fun1():99",
            "board.c:fun1():99",
            "nosuch.c:1",
        ],
    );
    let (warnings, _notes) = app.apply_launch_breakpoints(&rc);
    assert_eq!(warnings.len(), 5, "{warnings:?}");
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("missing") && w.contains("function not found")),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("nope():2") && w.contains("not found in workspace")),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.starts_with("breakpoint fun1():99:") && w.contains("outside")),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("board.c:fun1():99:") && w.contains("outside")),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("nosuch.c") && w.contains("file not found")),
        "{warnings:?}"
    );
}

#[test]
fn breakpoints_are_shared_across_tabs_when_switching_files() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path();
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("src/board.c"), board_source()).unwrap();
    std::fs::write(ws.join("src/other.c"), device_source()).unwrap();

    let board = std::fs::canonicalize(ws.join("src/board.c")).unwrap();
    let other = std::fs::canonicalize(ws.join("src/other.c")).unwrap();
    let mut app = App::new(ws.to_path_buf()).unwrap();
    app.editor.open_pinned(&board).unwrap();
    app.debug_toggle_breakpoint_line(3);
    app.commit_breakpoint_condition(board.clone(), 3, "x > 0");
    app.commit_logpoint(board.clone(), 7, "a={a}");
    app.commit_hit_condition(board.clone(), 8, "5");
    app.editor
        .unverified_breakpoints
        .entry(board.clone())
        .or_default()
        .insert(3);
    app.broadcast_unverified_breakpoints_from_active();

    // 打开另一个文件成为新标签：新标签与 BREAKPOINTS 列表都仍保留
    // board.c 的断点、条件、日志、命中次数和未验证标记，启动收集的断点
    // 也带齐这些附属状态。
    app.editor.open_pinned(&other).unwrap();
    app.settle_breakpoint_state();
    assert_eq!(app.editor.path.as_deref(), Some(other.as_path()));
    assert!(
        app.editor
            .breakpoints
            .get(&board)
            .is_some_and(|lines| [3, 7, 8].iter().all(|n| lines.contains(n))),
        "新标签应继承全局行断点: {:?}",
        app.editor.breakpoints
    );
    assert_eq!(
        app.editor
            .breakpoint_conditions
            .get(&board)
            .and_then(|m| m.get(&3))
            .map(String::as_str),
        Some("x > 0"),
        "新标签应继承断点条件"
    );
    assert_eq!(
        app.editor
            .breakpoint_logs
            .get(&board)
            .and_then(|m| m.get(&7))
            .map(String::as_str),
        Some("a={a}"),
        "新标签应继承日志断点"
    );
    assert_eq!(
        app.editor
            .breakpoint_hit_conditions
            .get(&board)
            .and_then(|m| m.get(&8))
            .map(String::as_str),
        Some("5"),
        "新标签应继承命中次数"
    );
    assert!(
        app.editor
            .unverified_breakpoints
            .get(&board)
            .is_some_and(|lines| lines.contains(&3)),
        "新标签应继承未验证断点标记"
    );
    let items = app.breakpoint_items();
    let board_item = items
        .iter()
        .find(|item| item.path.as_path() == board.as_path() && item.line == 3)
        .expect("board.c:3 在列表中");
    assert_eq!(board_item.detail.as_deref(), Some("if x > 0"));
    let log_item = items
        .iter()
        .find(|item| item.path.as_path() == board.as_path() && item.line == 7)
        .expect("board.c:7 在列表中");
    assert_eq!(log_item.detail.as_deref(), Some("log a={a}"));
    assert!(
        items
            .iter()
            .any(|item| item.path.as_path() == board.as_path() && item.line == 8),
        "命中次数断点应出现在列表中"
    );
    let collected = app.collect_editor_breakpoints();
    let board_specs = &collected[&board];
    assert!(
        board_specs
            .iter()
            .any(|s| s.line == 7 && s.log_message.as_deref() == Some("a={a}")),
        "启动收集应带日志: {board_specs:?}"
    );
    assert!(
        board_specs
            .iter()
            .any(|s| s.line == 8 && s.hit_condition.as_deref() == Some("5")),
        "启动收集应带命中次数: {board_specs:?}"
    );

    // 在 other.c 加断点后切回 board.c，两个文件的断点都还在。
    app.debug_toggle_breakpoint_line(2);
    assert!(app.editor.breakpoints.contains_key(&board));
    assert!(
        app.editor
            .breakpoints
            .get(&other)
            .is_some_and(|lines| lines.contains(&2))
    );
    app.editor.select(0);
    app.settle_breakpoint_state();
    let labels: Vec<_> = app
        .breakpoint_items()
        .into_iter()
        .map(|item| item.label)
        .collect();
    assert!(labels.contains(&String::from("board.c:3")), "{labels:?}");
    assert!(labels.contains(&String::from("board.c:7")), "{labels:?}");
    assert!(labels.contains(&String::from("board.c:8")), "{labels:?}");
    assert!(labels.contains(&String::from("other.c:2")), "{labels:?}");

    // 从 BREAKPOINTS 列表删除 board.c:3 时，条件与未验证标记一并清理，
    // 且同步到所有标签，不能因为别的标签还留着旧副本而在切换后复活。
    app.sync_breakpoint_list();
    let idx = app
        .run_debug
        .breakpoints
        .iter()
        .position(|item| item.path.as_path() == board.as_path() && item.line == 3)
        .expect("board.c:3 在列表中");
    app.breakpoint_list_click(idx, true);
    assert!(
        app.editor.breakpoint_conditions.get(&board).is_none(),
        "删除断点应清掉条件并移除空外层条目: {:?}",
        app.editor.breakpoint_conditions
    );
    assert!(
        app.editor.unverified_breakpoints.get(&board).is_none(),
        "删除断点应清掉未验证标记: {:?}",
        app.editor.unverified_breakpoints
    );
    // 日志断点与命中次数断点同样能跨标签删除。
    app.remove_breakpoint_at(&board, 7);
    app.remove_breakpoint_at(&board, 8);
    assert!(app.editor.breakpoint_logs.get(&board).is_none());
    assert!(app.editor.breakpoint_hit_conditions.get(&board).is_none());
    app.editor.select(1);
    app.settle_breakpoint_state();
    assert!(app.editor.breakpoint_logs.get(&board).is_none());
    assert!(app.editor.breakpoint_hit_conditions.get(&board).is_none());
    assert!(app.editor.breakpoint_conditions.get(&board).is_none());
    assert!(app.editor.unverified_breakpoints.get(&board).is_none());
    assert!(
        app.breakpoint_items()
            .iter()
            .all(|item| item.path.as_path() != board.as_path()),
        "删除后列表不应再有 board.c 断点"
    );

    // 同一文件在两个编辑组各开一个标签：其中一个副本因编辑把断点从第 9 行
    // 重映射到第 10 行。snapshot 取仍在显示该文件的权威副本，不能把旧 9
    // 和新 10 做并集；settle 再把新行号同步到其它副本。
    app.editor.select(0);
    app.settle_breakpoint_state();
    app.debug_toggle_breakpoint_line(9);
    app.split_editor();
    app.editor.open_pinned(&other).unwrap();
    app.settle_breakpoint_state();
    let mut remapped = false;
    for ed in app.editor.editors.iter_mut() {
        if ed.path.as_deref() == Some(board.as_path()) {
            let lines = ed.breakpoints.get_mut(&board).expect("board.c 断点副本");
            assert!(lines.remove(&9));
            lines.insert(10);
            remapped = true;
        }
    }
    assert!(remapped, "分割组应仍显示 board.c");
    let board_lines: Vec<usize> = app
        .breakpoint_items()
        .into_iter()
        .filter(|item| item.path.as_path() == board.as_path())
        .map(|item| item.line)
        .collect();
    assert_eq!(
        board_lines,
        vec![10],
        "重映射前后不能并集下发: {board_lines:?}"
    );
    let collected = app.collect_editor_breakpoints();
    let board_specs = &collected[&board];
    assert!(
        board_specs.iter().any(|s| s.line == 10) && !board_specs.iter().any(|s| s.line == 9),
        "启动收集应取权威副本的新行号: {board_specs:?}"
    );
    assert!(app.settle_breakpoint_state());
    assert!(
        app.editor
            .breakpoints
            .get(&board)
            .is_some_and(|lines| lines.contains(&10) && !lines.contains(&9)),
        "其它标签副本应同步新行号: {:?}",
        app.editor.breakpoints
    );
}
