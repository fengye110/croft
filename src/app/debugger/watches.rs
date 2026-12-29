//! Watch expressions: adding and removing them, evaluating them at each stop, and what
//! they keep when a session ends.

use super::*;

impl App {
    /// Re-evaluate every watch expression against the current stop. The
    /// current values become the previous stop's baseline first, so the
    /// changed-value highlight compares stop-to-stop (#112).
    pub(in crate::app) fn refresh_watches(&mut self) {
        if self.watch_exprs.is_empty() {
            return;
        }
        if std::mem::take(&mut self.watch_baseline_pending) {
            self.watch_prev = self
                .watch_vals
                .drain()
                .filter(|(_, (_, ok))| *ok)
                .map(|(k, (v, _))| (k, v))
                .collect();
        }
        if let Some(session) = self
            .debug
            .sessions
            .focused_mut()
            .filter(|s| s.phase == crate::dap::session::SessionPhase::Stopped)
        {
            for expr in &self.watch_exprs {
                session.evaluate(expr, "watch");
            }
        }
    }

    /// Append a watch expression (palette or the panel's add row) and
    /// evaluate it immediately when a session is paused.
    pub(in crate::app) fn add_watch_expression(&mut self, expr: String) {
        let expr = expr.trim().to_string();
        if expr.is_empty() {
            self.status = String::from("Enter an expression to watch");
            return;
        }
        if self.watch_exprs.contains(&expr) {
            self.status = format!("Already watching {expr}");
            return;
        }
        self.watch_exprs.push(expr.clone());
        if let Some(session) = self
            .debug
            .sessions
            .focused_mut()
            .filter(|s| s.phase == crate::dap::session::SessionPhase::Stopped)
        {
            session.evaluate(&expr, "watch");
        }
        self.status = format!("Watching {expr}");
    }

    pub(in crate::app) fn remove_watch_expression(&mut self, idx: usize) {
        if idx < self.watch_exprs.len() {
            let expr = self.watch_exprs.remove(idx);
            self.watch_vals.remove(&expr);
            self.watch_refs.remove(&expr);
            self.watch_expanded.remove(&expr);
            self.watch_prev.remove(&expr);
            self.status = format!("Stopped watching {expr}");
            // WATCH 面板删除表达式时同步删除控制台创建的 GDB watchpoint，
            // 否则 `info watch` 中仍会留下已被删除的 watch。
            self.delete_console_watchpoints(&[expr.as_str()]);
        }
    }

    /// 把 WATCH 面板中删除/编辑的表达式同步回 GDB：删除控制台 `watch` /
    /// `rwatch` / `awatch` 创建的对应 watchpoint，保留其它表达式。
    /// `exprs` 为空表示清空全部控制台 watchpoint。
    pub(in crate::app) fn delete_console_watchpoints(&mut self, exprs: &[&str]) {
        let mut numbers = Vec::new();
        if exprs.is_empty() {
            numbers.extend(self.debug.console_watchpoints.keys().copied());
            self.debug.console_watchpoints.clear();
        } else {
            let mut keep = std::collections::HashMap::new();
            for (number, watched) in self.debug.console_watchpoints.drain() {
                if exprs.iter().any(|e| e.trim() == watched.trim()) {
                    numbers.push(number);
                } else {
                    keep.insert(number, watched);
                }
            }
            self.debug.console_watchpoints = keep;
        }
        numbers.sort_unstable();
        if numbers.is_empty() {
            return;
        }
        if let Some(session) = self.debug.sessions.focused_mut() {
            session.delete_breakpoints(&numbers);
        }
    }

    /// 原位替换第 `idx` 条 watch 表达式：清除它缓存的值与展开状态，暂停时
    /// 立即求值新表达式。行位置不变，表达式未变化时幂等。
    pub(in crate::app) fn edit_watch_expression(&mut self, idx: usize, expr: String) {
        let expr = expr.trim().to_string();
        if expr.is_empty() {
            self.status = String::from("Enter an expression to watch");
            return;
        }
        let Some(old) = self.watch_exprs.get(idx).cloned() else {
            return;
        };
        if old == expr {
            self.status = format!("Watching {expr}");
            return;
        }
        if self
            .watch_exprs
            .iter()
            .enumerate()
            .any(|(i, e)| i != idx && e == &expr)
        {
            self.status = format!("Already watching {expr}");
            return;
        }
        // 旧表达式若对应控制台创建的 GDB watchpoint，替换前先同步删除，
        // 避免 `info watch` 中残留被编辑掉的表达式。
        self.delete_console_watchpoints(&[old.as_str()]);
        self.watch_exprs[idx] = expr.clone();
        self.watch_vals.remove(&old);
        self.watch_refs.remove(&old);
        self.watch_expanded.remove(&old);
        self.watch_prev.remove(&old);
        if let Some(session) = self
            .debug
            .sessions
            .focused_mut()
            .filter(|s| s.phase == crate::dap::session::SessionPhase::Stopped)
        {
            session.evaluate(&expr, "watch");
        }
        self.status = format!("Watching {expr}");
    }

    /// WATCH 行的 Edit Expression 入口：与 Add 相同的输入弹窗，预填原表达式
    /// 并提供同样的补全候选。
    pub(in crate::app) fn open_edit_watch_prompt(&mut self, idx: usize) {
        use crate::widgets::input_prompt::{InputPrompt, InputPurpose};
        let Some(expr) = self.watch_exprs.get(idx).cloned() else {
            return;
        };
        self.load_watch_completion_scopes();
        let candidates = self.watch_completion_candidates();
        self.open_input_prompt(
            InputPrompt::new(
                InputPurpose::EditWatch { index: idx },
                "Edit Watch Expression",
                "expression",
            )
            .with_value(expr)
            .with_completions(candidates),
        );
    }

    /// The "+ Add Expression" affordance (panel row or palette): a single-line
    /// input popup, per croft's inputs-in-popups rule.
    pub(in crate::app) fn open_add_watch_prompt(&mut self) {
        use crate::widgets::input_prompt::{InputPrompt, InputPurpose};
        self.load_watch_completion_scopes();
        let candidates = self.watch_completion_candidates();
        self.open_input_prompt(
            InputPrompt::new(InputPurpose::AddWatch, "Add Watch Expression", "expression")
                .with_completions(candidates),
        );
    }

    /// 输入框若正用于 Add Watch Expression，则用最新变量树刷新补全。
    /// 全局作用域按需加载完成、或新一帧的变量返回时调用。
    pub(in crate::app) fn refresh_add_watch_completions(&mut self) {
        if !self.input_prompt.as_ref().is_some_and(|p| {
            matches!(
                p.purpose,
                crate::widgets::input_prompt::InputPurpose::AddWatch
                    | crate::widgets::input_prompt::InputPurpose::EditWatch { .. }
            )
        }) {
            return;
        }
        self.load_watch_completion_scopes();
        self.load_watch_member_completions();
        let candidates = self.watch_completion_candidates();
        if let Some(prompt) = self.input_prompt.as_mut() {
            prompt.set_completions(candidates);
        }
    }

    /// 输入正在补全结构体成员的路径（`port->`、`payload.`、`arr[1].` 等）时，
    /// 沿路径按需请求尚未加载的变量子项；每次响应回来由
    /// `refresh_add_watch_completions` 继续向下解析并刷新成员候选。
    fn load_watch_member_completions(&mut self) {
        let Some(prefix) = self
            .input_prompt
            .as_ref()
            .map(|p| p.completion_prefix_text())
        else {
            return;
        };
        let Some((target, arrow)) = watch_member_target(&prefix) else {
            return;
        };
        let Some(session) = self
            .debug
            .sessions
            .focused_mut()
            .filter(|s| s.phase == crate::dap::session::SessionPhase::Stopped)
        else {
            return;
        };
        let mut scan = WatchCompletionScan::new(Some((target, arrow)));
        scan.walk_session(session);
        for reference in scan.requests {
            session.expand_variable(reference);
        }
    }

    /// 对尚未加载的变量作用域（如 Cortex-M3 的 Globals / Statics）发一次
    /// variables 请求，供 Add Watch Expression 补全使用；不改变侧栏展开状态。
    fn load_watch_completion_scopes(&mut self) {
        let Some(session) = self.debug.sessions.focused_mut() else {
            return;
        };
        if session.phase != crate::dap::session::SessionPhase::Stopped {
            return;
        }
        let refs: Vec<i64> = session
            .scopes
            .iter()
            .filter(|scope| !scope.name.eq_ignore_ascii_case("registers"))
            .map(|scope| scope.variables_ref)
            .collect();
        for reference in refs {
            session.expand_variable(reference);
        }
    }

    /// 当前停止帧可加入 WATCH 的变量表达式：各变量作用域的顶层变量，以及
    /// 已加载的展开子项（Locals、Globals / Statics 等）。结构体成员用用户
    /// 风格的访问路径表示（如 `selected->head`、`payload.bytes`）。
    fn watch_completion_candidates(&self) -> Vec<String> {
        let Some(session) = self.debug.sessions.focused() else {
            return Vec::new();
        };
        if session.phase != crate::dap::session::SessionPhase::Stopped {
            return Vec::new();
        }
        let mut scan = WatchCompletionScan::new(None);
        scan.walk_session(session);
        scan.candidates
    }
}

impl App {
    /// A session ended: the expressions survive (they usually make sense for
    /// the next run too), but the values, the changed-value baseline, and the
    /// baseline latch are that session's — left in place they made every
    /// watch flash "changed" on a fresh session's first stop.
    pub(in crate::app) fn reset_watch_runtime(&mut self) {
        self.watch_vals.clear();
        self.watch_expanded.clear();
        self.watch_prev.clear();
        self.watch_baseline_pending = false;
        // 控制台 watchpoint 的 GDB 断点号只属于当前会话。
        self.debug.console_watchpoints.clear();
        self.clear_debug_handles();
    }

    /// Object references belong only to the currently inspected frame.
    /// Remember which watches to reopen by expression, never by object id.
    pub(in crate::app) fn clear_debug_handles(&mut self) {
        self.run_debug.dismiss_repl_completions();
        self.watch_refs.clear();
        self.debug.expanded.clear();
        self.debug.repl_results.clear();
    }
}

fn is_watch_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || matches!(first, '_' | '$'))
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
}

/// 适配器没有给子项 `evaluateName` 时，按访问路径拼出可求值表达式。
fn watch_child_expression(parent: &str, name: &str) -> Option<String> {
    if name == "*" {
        return Some(format!("(*{parent})"));
    }
    if let Some(index) = name.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return (!index.is_empty() && index.chars().all(|c| c.is_ascii_digit()))
            .then(|| format!("{parent}[{index}]"));
    }
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_digit()) {
        return Some(format!("{parent}[{name}]"));
    }
    is_watch_identifier(name).then(|| format!("{parent}.{name}"))
}

fn watch_variable_expression(
    variable: &crate::dap::session::Variable,
    parent: Option<&str>,
) -> Option<String> {
    if let Some(expr) = variable
        .evaluate_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(expr.to_string());
    }
    let name = variable.name.trim();
    match parent {
        None => is_watch_identifier(name).then(|| name.to_string()),
        Some(parent) => watch_child_expression(parent, name),
    }
}

/// Add Watch 补全的变量树扫描：收集用户风格的完整表达式候选，并在提供
/// 目标成员路径时记录需要按需展开的变量引用。
struct WatchCompletionScan<'a> {
    /// 正在补全成员的对象路径与操作符（`->` 为 true，`.` 为 false）。
    target: Option<(&'a str, bool)>,
    seen: std::collections::HashSet<String>,
    candidates: Vec<String>,
    requests: Vec<i64>,
}

impl<'a> WatchCompletionScan<'a> {
    fn new(target: Option<(&'a str, bool)>) -> Self {
        Self {
            target,
            seen: std::collections::HashSet::new(),
            candidates: Vec::new(),
            requests: Vec::new(),
        }
    }

    fn walk_session(&mut self, session: &crate::dap::session::DapSession) {
        for scope in &session.scopes {
            if scope.name.eq_ignore_ascii_case("registers") {
                continue;
            }
            if let Some(vars) = session.variables.get(&scope.variables_ref) {
                self.walk(session, vars, None, None, None, 0);
            }
        }
    }

    fn walk(
        &mut self,
        session: &crate::dap::session::DapSession,
        vars: &[crate::dap::session::Variable],
        parent_expr: Option<&str>,
        parent_display: Option<&str>,
        deref_base: Option<&str>,
        depth: usize,
    ) {
        const MAX_DEPTH: usize = 8;
        const MAX_CANDIDATES: usize = 4096;
        if depth > MAX_DEPTH || self.candidates.len() >= MAX_CANDIDATES {
            return;
        }
        for variable in vars {
            if self.candidates.len() >= MAX_CANDIDATES {
                break;
            }
            let Some(expr) = watch_variable_expression(variable, parent_expr) else {
                continue;
            };
            let display = watch_display_expression(variable, parent_display, deref_base, &expr);
            if self.seen.insert(display.clone()) {
                self.candidates.push(display.clone());
            }
            let is_deref = variable.name.trim() == "*";
            if let Some((target, arrow)) = self.target
                && variable.variables_ref > 0
                && !session.variables.contains_key(&variable.variables_ref)
                && !self.requests.contains(&variable.variables_ref)
                && (watch_path_matches(&display, target, arrow)
                    || watch_path_matches(&expr, target, arrow)
                    || (is_deref
                        && parent_display.is_some_and(|parent| {
                            watch_path_matches(&format!("{parent}->"), target, arrow)
                        })))
            {
                self.requests.push(variable.variables_ref);
            }
            let child_deref_base = if is_deref { parent_display } else { None };
            if variable.variables_ref > 0
                && let Some(children) = session.variables.get(&variable.variables_ref)
            {
                self.walk(
                    session,
                    children,
                    Some(&expr),
                    Some(&display),
                    child_deref_base,
                    depth + 1,
                );
            }
        }
    }
}

/// 用户风格的补全表达式：优先把适配器的 `evaluateName` 归一化成
/// `p->field`，否则按父路径与变量名拼接（解引用节点 `*` 下的成员用 `->`）。
fn watch_display_expression(
    variable: &crate::dap::session::Variable,
    parent_display: Option<&str>,
    deref_base: Option<&str>,
    fallback: &str,
) -> String {
    if let Some(eval) = variable
        .evaluate_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return normalize_watch_expression(eval);
    }
    let name = variable.name.trim();
    if name == "*" {
        return fallback.to_string();
    }
    if let Some(index) = name.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
        && !index.is_empty()
        && index.chars().all(|c| c.is_ascii_digit())
    {
        return match parent_display {
            Some(parent) => format!("{parent}[{index}]"),
            None => fallback.to_string(),
        };
    }
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_digit()) {
        return match parent_display {
            Some(parent) => format!("{parent}[{name}]"),
            None => fallback.to_string(),
        };
    }
    if !is_watch_identifier(name) {
        return fallback.to_string();
    }
    if let Some(base) = deref_base {
        return format!("{base}->{name}");
    }
    match parent_display {
        Some(parent) => format!("{parent}.{name}"),
        None => name.to_string(),
    }
}

/// 把 `(*p).field` 归一化为 `p->field`，让用户能继续用箭头语法输入成员；
/// 解引用节点本身 `(*p)` 保持原样。
fn normalize_watch_expression(expr: &str) -> String {
    let expr = expr.trim();
    if let Some(rest) = expr.strip_prefix("(*")
        && let Some((inside, tail)) = split_matching_paren(rest)
    {
        let inside = normalize_watch_expression(inside);
        if let Some(member) = tail.strip_prefix('.') {
            return format!("{inside}->{}", normalize_watch_expression(member));
        }
        if tail.starts_with("->") {
            return format!("{inside}{}", normalize_watch_expression(tail));
        }
        return format!("(*{inside}){}", normalize_watch_expression(tail));
    }
    if let Some(rest) = expr.strip_prefix('(')
        && let Some((inside, tail)) = split_matching_paren(rest)
        && (inside.starts_with("(*") || inside.starts_with('*'))
        && !tail.is_empty()
    {
        let inner = normalize_watch_expression(inside);
        if let Some(member) = tail.strip_prefix('.') {
            return normalize_watch_expression(&format!("{inner}.{member}"));
        }
        return format!("{inner}{}", normalize_watch_expression(tail));
    }
    expr.to_string()
}

/// 给定 `(` 之后的部分，返回匹配该 `(` 的 `)` 内部与之后的剩余。
fn split_matching_paren(rest: &str) -> Option<(&str, &str)> {
    let mut depth = 1usize;
    for (i, c) in rest.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&rest[..i], &rest[i + c.len_utf8()..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// 从光标前的补全前缀拆出当前成员所属的对象路径与访问操作符（`->` 为
/// true，`.` 为 false）。例如 `port->` → (`port`, true)、
/// `channels[1].he` → (`channels[1]`, false)。没有成员分隔符时返回 None。
fn watch_member_target(prefix: &str) -> Option<(&str, bool)> {
    let bytes = prefix.as_bytes();
    let mut parens = 0i32;
    let mut brackets = 0i32;
    let mut last: Option<(usize, bool)> = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => parens += 1,
            b')' => parens = (parens - 1).max(0),
            b'[' => brackets += 1,
            b']' => brackets = (brackets - 1).max(0),
            b'-' if parens == 0 && brackets == 0 && bytes.get(i + 1) == Some(&b'>') => {
                last = Some((i, true));
                i += 1;
            }
            b'.' if parens == 0 && brackets == 0 => {
                last = Some((i, false));
            }
            _ => {}
        }
        i += 1;
    }
    let (pos, arrow) = last?;
    let target = &prefix[..pos];
    (!target.is_empty()).then_some((target, arrow))
}

/// 节点路径 `alias` 是否就是目标对象，或目标是该节点的后代路径、
/// 因而必须先加载它的子项才能继续解析。
fn watch_path_matches(alias: &str, target: &str, arrow: bool) -> bool {
    if alias == target || (arrow && alias == format!("{target}->")) {
        return true;
    }
    let Some(rest) = target.strip_prefix(alias) else {
        return false;
    };
    rest.starts_with('.')
        || rest.starts_with('[')
        || rest.starts_with("->")
        || (alias.ends_with("->") && !rest.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variable(name: &str, evaluate_name: Option<&str>) -> crate::dap::session::Variable {
        crate::dap::session::Variable {
            name: name.to_string(),
            value: String::new(),
            type_name: String::new(),
            variables_ref: 0,
            evaluate_name: evaluate_name.map(str::to_string),
        }
    }

    #[test]
    fn watch_completion_expressions_cover_top_level_and_nested_paths() {
        assert_eq!(
            watch_variable_expression(&variable("x", None), None).as_deref(),
            Some("x")
        );
        assert_eq!(
            watch_variable_expression(&variable("counter", Some("counter")), None).as_deref(),
            Some("counter")
        );
        // 合成行（如返回值）不是可输入表达式，跳过。
        assert_eq!(
            watch_variable_expression(&variable("(return value)", None), None),
            None
        );

        // 没有 evaluateName 的子项按访问路径构造。
        assert_eq!(
            watch_variable_expression(&variable("head", None), Some("channels[1]")).as_deref(),
            Some("channels[1].head")
        );
        assert_eq!(
            watch_variable_expression(&variable("[2]", None), Some("channels")).as_deref(),
            Some("channels[2]")
        );
        assert_eq!(
            watch_variable_expression(&variable("1", None), Some("channels")).as_deref(),
            Some("channels[1]")
        );
        assert_eq!(
            watch_variable_expression(&variable("*", None), Some("selected")).as_deref(),
            Some("(*selected)")
        );
        assert_eq!(
            watch_variable_expression(&variable("mode", None), Some("(*selected)")).as_deref(),
            Some("(*selected).mode")
        );
        // 适配器的 evaluateName 优先于按名字拼接。
        assert_eq!(
            watch_variable_expression(&variable("weird name", Some("x.field")), None).as_deref(),
            Some("x.field")
        );
        // 无法构造合法访问路径的合成子项跳过。
        assert_eq!(
            watch_variable_expression(&variable("a-b", None), Some("x")),
            None
        );
    }

    #[test]
    fn watch_member_target_splits_object_path_and_operator() {
        assert_eq!(watch_member_target("port->"), Some(("port", true)));
        assert_eq!(watch_member_target("port->x"), Some(("port", true)));
        assert_eq!(watch_member_target("payload."), Some(("payload", false)));
        assert_eq!(watch_member_target("payload.by"), Some(("payload", false)));
        assert_eq!(
            watch_member_target("channels[1]."),
            Some(("channels[1]", false))
        );
        assert_eq!(
            watch_member_target("selected->inner->"),
            Some(("selected->inner", true))
        );
        assert_eq!(
            watch_member_target("(*selected)."),
            Some(("(*selected)", false))
        );
        assert_eq!(watch_member_target("port"), None);
        assert_eq!(watch_member_target("."), None);
        assert_eq!(watch_member_target(""), None);
    }

    #[test]
    fn watch_display_normalizes_pointer_deref_and_uses_arrow_members() {
        assert_eq!(
            normalize_watch_expression("(*selected).head"),
            "selected->head"
        );
        assert_eq!(normalize_watch_expression("(*selected)"), "(*selected)");
        assert_eq!(
            normalize_watch_expression("(*selected).head.flag"),
            "selected->head.flag"
        );
        assert_eq!(
            normalize_watch_expression("(*(*selected).next).value"),
            "selected->next->value"
        );
        assert_eq!(
            normalize_watch_expression("((*selected)).head"),
            "selected->head"
        );
        assert_eq!(
            normalize_watch_expression("channels[1].head"),
            "channels[1].head"
        );
        // 无 evaluateName 的局部指针成员用 `->`，数组元素直接拼下标。
        assert_eq!(
            watch_display_expression(
                &variable("head", None),
                Some("(*port)"),
                Some("port"),
                "(*port).head"
            ),
            "port->head"
        );
        assert_eq!(
            watch_display_expression(
                &variable("bytes", None),
                Some("payload"),
                None,
                "payload.bytes"
            ),
            "payload.bytes"
        );
        assert_eq!(
            watch_display_expression(
                &variable("[1]", None),
                Some("channels"),
                None,
                "channels[1]"
            ),
            "channels[1]"
        );
        // 有 evaluateName 时以适配器路径为准并归一化。
        assert_eq!(
            watch_display_expression(
                &variable("head", Some("(*selected).head")),
                None,
                None,
                "fallback"
            ),
            "selected->head"
        );
        // 解引用节点本身保留 `(*port)`。
        assert_eq!(
            watch_display_expression(&variable("*", None), Some("port"), None, "(*port)"),
            "(*port)"
        );
    }

    #[test]
    fn watch_path_matching_requests_ancestors_and_deref_containers() {
        // selected-> 的对象是 selected；selected 与解引用容器 selected-> 都要匹配。
        assert!(watch_path_matches("selected", "selected", true));
        assert!(watch_path_matches("selected->", "selected", true));
        assert!(!watch_path_matches("selected->", "selected", false));
        // selected->inner 需要沿 selected、selected-> 继续解析。
        assert!(watch_path_matches("selected", "selected->inner", true));
        assert!(watch_path_matches("selected->", "selected->inner", true));
        assert!(watch_path_matches(
            "selected->inner",
            "selected->inner",
            false
        ));
        // 无关变量与无关成员不触发请求。
        assert!(!watch_path_matches("counter", "selected->inner", true));
        assert!(!watch_path_matches("selected->other", "selected", true));
    }
}
