//! 适配器主动报告的断点变更：GDB 调试控制台执行 `break` / `delete` /
//! `watch` / `rwatch` / `awatch` 后，把结果同步进编辑器断点、BREAKPOINTS 与 WATCH。

use super::*;

/// 删除某断点行在条件/日志/命中次数表中的附加信息，空路径表也清理。
fn remove_breakpoint_annotation_line(
    map: &mut std::collections::HashMap<PathBuf, std::collections::HashMap<usize, String>>,
    path: &Path,
    line: usize,
) {
    if let Some(entries) = map.get_mut(path) {
        entries.remove(&line);
        if entries.is_empty() {
            map.remove(path);
        }
    }
}

impl App {
    /// 处理桥接层发来的 `croft/breakpoint` 事件。
    pub(in crate::app) fn apply_adapter_breakpoint_change(
        &mut self,
        change: crate::dap::session::AdapterBreakpointChange,
    ) {
        if change.watchpoint {
            self.apply_adapter_watchpoint(change);
            return;
        }
        if let (Some(path), true) = (change.path.clone(), change.line > 0) {
            self.apply_adapter_source_breakpoint(
                &path,
                change.line,
                change.deleted,
                change.still_present,
            );
        } else if let Some(function) = change.function.clone() {
            self.apply_adapter_function_breakpoint(&function, change.deleted, change.still_present);
        }
    }

    /// 源码断点变更：更新编辑器断点表、BREAKPOINTS 与各会话的本地断点存根。
    /// 不向适配器重新发送 `setBreakpoints`，避免与刚发生的控制台命令打回环。
    fn apply_adapter_source_breakpoint(
        &mut self,
        path: &Path,
        line: usize,
        deleted: bool,
        still_present: bool,
    ) {
        if deleted && still_present {
            return;
        }
        self.merge_breakpoint_state_into_active();
        if deleted {
            if let Some(lines) = self.editor.breakpoints.get_mut(path) {
                lines.remove(&line);
                if lines.is_empty() {
                    self.editor.breakpoints.remove(path);
                }
            }
            remove_breakpoint_annotation_line(&mut self.editor.breakpoint_conditions, path, line);
            remove_breakpoint_annotation_line(&mut self.editor.breakpoint_logs, path, line);
            remove_breakpoint_annotation_line(
                &mut self.editor.breakpoint_hit_conditions,
                path,
                line,
            );
            if let Some(lines) = self.editor.unverified_breakpoints.get_mut(path) {
                lines.remove(&line);
                if lines.is_empty() {
                    self.editor.unverified_breakpoints.remove(path);
                }
            }
            self.status = format!(
                "Breakpoint removed from {}",
                super::breakpoints::breakpoint_where(path, line)
            );
        } else if self
            .editor
            .breakpoints
            .entry(path.to_path_buf())
            .or_default()
            .insert(line)
        {
            self.status = format!(
                "Breakpoint set at {}",
                super::breakpoints::breakpoint_where(path, line)
            );
        }
        self.broadcast_breakpoint_state_from_active();
        let lines = self
            .editor
            .breakpoints
            .get(path)
            .cloned()
            .unwrap_or_default();
        let specs = self.editor.source_breakpoints(path, &lines);
        for session in self.debug.sessions.iter_mut() {
            session.remember_breakpoints(path, &specs);
            if deleted && let Some(lines) = session.unverified_breakpoints.get_mut(path) {
                lines.remove(&line);
                if lines.is_empty() {
                    session.unverified_breakpoints.remove(path);
                }
            }
        }
        self.sync_breakpoint_list();
    }

    /// 函数断点变更：更新函数断点列表与各会话的本地存根（不重发请求）。
    fn apply_adapter_function_breakpoint(
        &mut self,
        name: &str,
        deleted: bool,
        still_present: bool,
    ) {
        let name = name.trim();
        if name.is_empty() || (deleted && still_present) {
            return;
        }
        if deleted {
            let before = self.function_breakpoints.len();
            self.function_breakpoints.retain(|n| n != name);
            if self.function_breakpoints.len() != before {
                self.status = format!("Function breakpoint removed: {name}");
            }
        } else if !self.function_breakpoints.iter().any(|n| n == name) {
            self.function_breakpoints.push(name.to_string());
            self.status = format!("Function breakpoint: {name}");
        }
        let names = self.function_breakpoints.clone();
        for session in self.debug.sessions.iter_mut() {
            session.function_breakpoints = names.clone();
        }
        self.sync_breakpoint_list();
    }

    /// watchpoint 变更：新增表达式进入 WATCH 并求值；控制台 `delete` 删除
    /// watchpoint 且同表达式已无其它 watchpoint 时从 WATCH 移除。
    fn apply_adapter_watchpoint(&mut self, change: crate::dap::session::AdapterBreakpointChange) {
        let expression = change
            .expression
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if change.deleted {
            let expr = self
                .debug
                .console_watchpoints
                .remove(&change.number)
                .or(expression);
            let Some(expr) = expr else {
                return;
            };
            let other_active = self
                .debug
                .console_watchpoints
                .values()
                .any(|other| other.trim() == expr.trim());
            if change.still_present || other_active {
                return;
            }
            if let Some(idx) = self
                .watch_exprs
                .iter()
                .position(|w| w.trim() == expr.trim())
            {
                self.remove_watch_expression(idx);
            }
        } else if let Some(expr) = expression {
            self.debug
                .console_watchpoints
                .insert(change.number, expr.clone());
            if let Some(existing) = self
                .watch_exprs
                .iter()
                .find(|w| w.trim() == expr.trim())
                .cloned()
            {
                // 同名表达式已在 WATCH 中（例如先前通过 Add Expression 添加）：
                // 控制台创建 watchpoint 后重新求值，刷新显示值。
                self.watch_vals.remove(&existing);
                if let Some(session) = self
                    .debug
                    .sessions
                    .focused_mut()
                    .filter(|s| s.phase == crate::dap::session::SessionPhase::Stopped)
                {
                    session.evaluate(&existing, "watch");
                }
            } else {
                self.add_watch_expression(expr);
            }
        }
    }
}
