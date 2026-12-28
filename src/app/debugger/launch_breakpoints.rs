//! `launch.json` 的 `"breakpoints"`：启动调试前把配置项解析为源码行断点或
//! 函数断点，并合并进编辑器断点状态与函数断点列表。

use super::*;
use crate::dap::configs::{LaunchBreakpoint, ResolvedConfig};
use crate::outline_syntax::{FunctionSpan, function_spans_for_lines};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Default)]
struct LaunchBreakpointResolution {
    source: Vec<(PathBuf, usize)>,
    functions: Vec<String>,
    warnings: Vec<String>,
    /// 成功解析并应用的条目（写入 Debug Console，告诉用户配置到了哪里）。
    notes: Vec<String>,
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 工作区文件索引。`board.c` 这类只有文件名的配置按 basename 在工作区中查找，
/// 文件索引只在需要搜索时惰性构建一次。
struct WorkspaceFiles<'a> {
    root: &'a Path,
    index: Option<Vec<PathBuf>>,
}

impl<'a> WorkspaceFiles<'a> {
    fn new(root: &'a Path) -> Self {
        Self { root, index: None }
    }

    fn list(&mut self) -> &[PathBuf] {
        let root = self.root;
        self.index.get_or_insert_with(|| {
            let mut files = Vec::new();
            for entry in ignore::WalkBuilder::new(root)
                .git_ignore(true)
                .require_git(false)
                .filter_entry(|entry| {
                    entry.depth() == 0
                        || !entry.file_type().is_some_and(|kind| kind.is_dir())
                        || !crate::file_index::is_noise_dir(entry.file_name())
                })
                .build()
            {
                let Ok(entry) = entry else { continue };
                if entry.file_type().is_some_and(|kind| kind.is_file()) {
                    files.push(entry.into_path());
                }
            }
            files.sort();
            files
        })
    }

    /// 把配置中的文件（`board.c`、`src/board.c` 或绝对路径）解析为工作区里
    /// 的实际文件。文件直接存在时不扫描工作区。
    fn resolve_file(&mut self, spec: &Path) -> Option<PathBuf> {
        if spec.is_file() {
            return Some(canonical(spec));
        }
        let rel = spec.strip_prefix(self.root).ok()?;
        if rel.as_os_str().is_empty() {
            return None;
        }
        let single = rel.components().count() == 1;
        self.list();
        let root = self.root;
        let mut matches: Vec<PathBuf> = self
            .index
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .filter(|path| {
                path.strip_prefix(root).is_ok_and(|p| {
                    if single {
                        p.file_name() == rel.file_name()
                    } else {
                        p == rel || p.ends_with(rel)
                    }
                })
            })
            .cloned()
            .collect();
        matches.sort_by(|a, b| {
            a.components()
                .count()
                .cmp(&b.components().count())
                .then_with(|| a.cmp(b))
        });
        matches.into_iter().next().map(|path| canonical(&path))
    }
}

fn read_lines(path: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.lines().map(str::to_string).collect())
}

fn find_symbol(path: &Path, lines: &[String], function: &str) -> Option<FunctionSpan> {
    function_spans_for_lines(path, lines)
        .into_iter()
        .find(|span| {
            span.name == function
                || span.name.rsplit("::").next() == Some(function)
                || span.name.rsplit('.').next() == Some(function)
        })
}

fn load_symbol(path: &Path, function: &str) -> Option<FunctionSpan> {
    let text = std::fs::read_to_string(path).ok()?;
    if !text.contains(function) {
        return None;
    }
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    find_symbol(path, &lines, function)
}

/// 函数断点的目标行：无偏移时为函数名所在行（1-based）；`fun():N` 把函数名
/// 行算作第 1 行，偏移后的行必须仍在该函数定义范围内。
fn function_line(span: &FunctionSpan, offset: Option<u64>) -> Result<usize, String> {
    let start = span.name_line as usize + 1;
    let Some(offset) = offset else {
        return Ok(start);
    };
    if offset == 0 {
        return Err(String::from("line offset must be >= 1"));
    }
    let target = usize::try_from(offset - 1)
        .ok()
        .and_then(|delta| start.checked_add(delta))
        .ok_or_else(|| String::from("line offset overflow"))?;
    let end = span.end_line as usize + 1;
    if target > end {
        return Err(format!(
            "function {} spans lines {start}..{end}; line {} is outside it",
            span.name, offset
        ));
    }
    Ok(target)
}

fn find_function_in_workspace(
    function: &str,
    preferred: &[PathBuf],
    files: &mut WorkspaceFiles<'_>,
) -> Option<(PathBuf, FunctionSpan)> {
    let mut tried = BTreeSet::new();
    for path in preferred {
        let file = canonical(path);
        if !tried.insert(file.clone()) {
            continue;
        }
        if let Some(span) = load_symbol(&file, function) {
            return Some((file, span));
        }
    }
    for path in files.list() {
        let file = canonical(path);
        if !tried.insert(file.clone()) {
            continue;
        }
        if crate::highlight::lang_for_path(&file).is_none() {
            continue;
        }
        if let Some(span) = load_symbol(&file, function) {
            return Some((file, span));
        }
    }
    None
}

fn resolve_launch_breakpoints(
    specs: &[LaunchBreakpoint],
    root: &Path,
    preferred: &[PathBuf],
) -> LaunchBreakpointResolution {
    let mut out = LaunchBreakpointResolution::default();
    let mut files = WorkspaceFiles::new(root);
    let mut seen_source = BTreeSet::new();
    let mut seen_functions = BTreeSet::new();
    let mut push_source = |path: PathBuf, line: usize, out: &mut LaunchBreakpointResolution| {
        if seen_source.insert((path.clone(), line)) {
            out.notes.push(format!(
                "breakpoint {}",
                super::breakpoints::breakpoint_where(&path, line)
            ));
            out.source.push((path, line));
        }
    };
    for spec in specs {
        match spec {
            LaunchBreakpoint::Function { name } => {
                if seen_functions.insert(name.clone()) {
                    out.notes.push(format!("function breakpoint {name}"));
                    out.functions.push(name.clone());
                }
            }
            LaunchBreakpoint::Source { path, line } => {
                let Some(file) = files.resolve_file(path) else {
                    out.warnings
                        .push(format!("breakpoint {}: file not found", path.display()));
                    continue;
                };
                match usize::try_from(*line) {
                    Ok(line) => push_source(file, line, &mut out),
                    Err(_) => out.warnings.push(format!(
                        "breakpoint {}:{}: line number is too large",
                        path.display(),
                        line
                    )),
                }
            }
            LaunchBreakpoint::FileFunction { path, function } => {
                let Some(file) = files.resolve_file(path) else {
                    out.warnings.push(format!(
                        "breakpoint {}:{function}: file not found",
                        path.display()
                    ));
                    continue;
                };
                let Some(lines) = read_lines(&file) else {
                    out.warnings.push(format!(
                        "breakpoint {}:{function}: cannot read file",
                        file.display()
                    ));
                    continue;
                };
                let Some(span) = find_symbol(&file, &lines, function) else {
                    out.warnings.push(format!(
                        "breakpoint {}:{function}: function not found in {}",
                        path.display(),
                        file.display()
                    ));
                    continue;
                };
                match function_line(&span, None) {
                    Ok(line) => push_source(file, line, &mut out),
                    Err(error) => out
                        .warnings
                        .push(format!("breakpoint {}:{function}: {error}", path.display())),
                }
            }
            LaunchBreakpoint::FunctionLine { function, line } => {
                let Some((file, span)) =
                    find_function_in_workspace(function, preferred, &mut files)
                else {
                    out.warnings.push(format!(
                        "breakpoint {function}():{line}: function not found in workspace"
                    ));
                    continue;
                };
                match function_line(&span, Some(*line)) {
                    Ok(target) => push_source(file, target, &mut out),
                    Err(error) => out
                        .warnings
                        .push(format!("breakpoint {function}():{line}: {error}")),
                }
            }
            LaunchBreakpoint::FileFunctionLine {
                path,
                function,
                line,
            } => {
                let Some(file) = files.resolve_file(path) else {
                    out.warnings.push(format!(
                        "breakpoint {}:{function}():{line}: file not found",
                        path.display()
                    ));
                    continue;
                };
                let Some(lines) = read_lines(&file) else {
                    out.warnings.push(format!(
                        "breakpoint {}:{function}():{line}: cannot read file",
                        file.display()
                    ));
                    continue;
                };
                let Some(span) = find_symbol(&file, &lines, function) else {
                    out.warnings.push(format!(
                        "breakpoint {}:{function}():{line}: function not found in {}",
                        path.display(),
                        file.display()
                    ));
                    continue;
                };
                match function_line(&span, Some(*line)) {
                    Ok(target) => push_source(file, target, &mut out),
                    Err(error) => out.warnings.push(format!(
                        "breakpoint {}:{function}():{line}: {error}",
                        path.display()
                    )),
                }
            }
        }
    }
    out
}

impl App {
    /// 在 BREAKPOINTS 列表点击函数断点：跳到已打开标签或工作区里的函数定义。
    pub(in crate::app) fn open_function_breakpoint(&mut self, function: &str) {
        let root = self.active_workspace_root();
        // 覆盖所有编辑组中已打开的标签，而不仅是当前聚焦组。
        let preferred = self.open_tab_paths();
        let mut files = WorkspaceFiles::new(&root);
        let Some((path, span)) = find_function_in_workspace(function, &preferred, &mut files)
        else {
            self.status = format!("Could not find function {function}");
            return;
        };
        if let Err(e) = self.open_at(&path, span.name_line as usize, 0) {
            self.status = format!("Could not open {}: {e}", path.display());
        }
    }

    /// 把 `launch.json` 的 `"breakpoints"` 应用到编辑器源码行断点与函数断点。
    /// 返回 `(warnings, notes)`：无法解析的条目说明，以及成功应用的条目
    /// 说明，由调用方在会话启动后写入调试控制台。
    pub(in crate::app) fn apply_launch_breakpoints(
        &mut self,
        rc: &ResolvedConfig,
    ) -> (Vec<String>, Vec<String>) {
        if rc.breakpoints.is_empty() {
            return (Vec::new(), Vec::new());
        }
        // 覆盖所有编辑组中已打开的标签，而不仅是当前聚焦组。
        let preferred = self.open_tab_paths();
        let resolved =
            resolve_launch_breakpoints(&rc.breakpoints, &rc.workspace_folder, &preferred);
        // 先并入所有标签的已有断点，再把配置断点写入并广播，保证
        // 启动后切到其它文件（或其它标签已是活动页）时断点都在。
        self.merge_breakpoint_state_into_active();
        let mut changed_paths = BTreeSet::new();
        for (path, line) in resolved.source {
            if self
                .editor
                .breakpoints
                .entry(path.clone())
                .or_default()
                .insert(line)
            {
                changed_paths.insert(path);
            }
        }
        let mut functions_changed = false;
        for name in resolved.functions {
            if !self.function_breakpoints.contains(&name) {
                self.function_breakpoints.push(name);
                functions_changed = true;
            }
        }
        self.broadcast_breakpoint_state_from_active();
        if !changed_paths.is_empty() {
            for path in &changed_paths {
                self.resend_breakpoints(path);
            }
            self.sync_breakpoint_list();
        }
        if functions_changed {
            self.push_function_breakpoints();
        }
        (resolved.warnings, resolved.notes)
    }
}
