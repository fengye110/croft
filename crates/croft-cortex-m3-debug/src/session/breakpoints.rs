use super::*;

/// 断点位置种类：用于控制台 `info breakpoints`、`clear` 匹配以及
/// `croft/breakpoint` 事件同步编辑器与 BREAKPOINTS 面板。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum BpKind {
    Source { path: String, line: u64 },
    Function { name: String },
    Instruction { address: u32 },
}
impl BpKind {
    pub(super) fn same_location(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Source { path: a, line: x }, Self::Source { path: b, line: y }) => {
                x == y && a == b
            }
            (Self::Function { name: a }, Self::Function { name: b }) => a == b,
            (Self::Instruction { address: a }, Self::Instruction { address: b }) => a == b,
            _ => false,
        }
    }
    pub(super) fn emits_event(&self) -> bool {
        !matches!(self, Self::Instruction { .. })
    }
    fn event_body(&self, id: u32, change: &str, still_present: bool) -> Value {
        let mut body = json!({
            "change": change,
            "number": id,
            "watchpoint": false,
            "stillPresent": still_present
        });
        match self {
            Self::Source { path, line } => {
                body["path"] = json!(path);
                body["line"] = json!(line);
            }
            Self::Function { name } => body["function"] = json!(name),
            Self::Instruction { .. } => {}
        }
        body
    }
    pub(super) fn describe(&self) -> String {
        match self {
            Self::Source { path, line } => format!("{path}:{line}"),
            Self::Function { name } => name.clone(),
            Self::Instruction { address } => format!("*{address:#010x}"),
        }
    }
}

#[derive(Clone)]
pub(super) struct Rule {
    pub points: Vec<u32>,
    pub spec: Value,
    pub id: u32,
    pub hits: u64,
    pub kind: BpKind,
}

/// 控制台 `watch` / `rwatch` / `awatch` 创建并在 RSP 安装的 watchpoint。
/// 与 DAP `setDataBreakpoints` 的集合分开保存，删除时互不影响。
#[derive(Clone)]
pub(super) struct CliWatch {
    pub id: u32,
    pub expr: String,
    /// RSP watchpoint 类型：2 写、3 读、4 读写。
    pub kind: u8,
    pub addr: u32,
    pub size: u32,
}
fn count(expr: &str, hit: u64) -> Result<bool> {
    let e = expr.trim();
    if e.is_empty() {
        return Ok(true);
    }
    for prefix in [">=", "==", "%", ""] {
        if let Some(n) = e.strip_prefix(prefix) {
            let n = n.trim().parse::<u64>()?;
            ensure!(n > 0, "expected positive hit count");
            return Ok(match prefix {
                ">=" => hit >= n,
                "%" => hit.is_multiple_of(n),
                _ => hit == n,
            });
        }
    }
    unreachable!()
}
impl Session {
    fn notify_breakpoint(&mut self, body: Value) {
        self.events.push(("croft/breakpoint", body));
    }
    pub(super) fn notify_watch_event(
        &mut self,
        id: u32,
        expression: &str,
        change: &str,
        still_present: bool,
    ) {
        self.notify_breakpoint(json!({
            "change": change,
            "number": id,
            "watchpoint": true,
            "expression": expression,
            "stillPresent": still_present
        }));
    }
    fn sites(
        &self,
        b: &Value,
        file: Option<&str>,
        function: bool,
    ) -> Result<(Vec<u32>, Option<u64>)> {
        if function {
            let name = field(b, "name")?;
            let hits = self
                .img
                .funcs
                .iter()
                .filter(|(_, v)| v.0 == name)
                .map(|(p, _)| *p)
                .collect::<Vec<_>>();
            ensure!(hits.len() == 1, "function missing or ambiguous");
            return Ok((hits, None));
        }
        if let Some(p) = file {
            let (pts, n) = self.img.source(p, b["line"].as_u64().context("line")?)?;
            return Ok((pts, Some(n)));
        }
        Ok((vec![address(b, "instructionReference")?], None))
    }
    fn add_point(&mut self, pc: u32) -> Result<(u32, u8)> {
        if self.bp_type == 0 {
            let n = self.img.code.get(&pc).context("invalid boundary")?.len();
            ensure!(
                self.map
                    .iter()
                    .any(|r| r.ram && r.exec && pc >= r.start && pc as u64 + n as u64 <= r.end),
                "executable RAM required"
            )
        }
        if let Some(old) = self.installed.iter().find(|v| v.0 == pc) {
            return Ok(*old);
        }
        let k = if self.instruction(pc)?.len() == 4 {
            3
        } else {
            2
        };
        self.c.point(true, self.bp_type, pc, k.into())?;
        self.installed.insert((pc, k));
        Ok((pc, k))
    }
    pub(super) fn replace(&mut self, a: &Value, cmd: &str) -> Result<Value> {
        let file = if cmd == "setBreakpoints" {
            Some(field(&a["source"], "path")?)
        } else {
            None
        };
        let key = file
            .map(|p| format!("src:{p}"))
            .unwrap_or_else(|| cmd.to_string());
        let input = a["breakpoints"].as_array().context("breakpoints")?;
        ensure!(input.len() <= 256, "breakpoint limit");
        let mut reply = vec![];
        let mut rules = vec![];
        for b in input {
            let item = (|| -> Result<Value> {
                let condition = b["condition"].as_str().unwrap_or("").trim();
                if !condition.is_empty() {
                    expr::validate(condition)?
                }
                count(b["hitCondition"].as_str().unwrap_or(""), 1)?;
                let (points, line) = self.sites(b, file, cmd == "setFunctionBreakpoints")?;
                ensure!(points.len() <= 32, "too many locations");
                for &pc in &points {
                    self.add_point(pc)?;
                }
                let prior = self
                    .rules
                    .get(&key)
                    .and_then(|v| v.iter().find(|r| &r.spec == b && r.points == points));
                let (id, hits) = if let Some(r) = prior {
                    (r.id, r.hits)
                } else {
                    self.serial = self
                        .serial
                        .checked_add(1)
                        .context("breakpoint id overflow")?;
                    (self.serial, 0)
                };
                let mut v = json!({"verified":true,"id":id,"instructionReference":format!("{:#010x}",points[0])});
                if let Some(line) = line {
                    v["line"] = json!(line)
                }
                if points.len() > 1 {
                    v["message"] = json!(format!("{} locations", points.len()))
                }
                let kind = if cmd == "setBreakpoints" {
                    BpKind::Source {
                        path: file.unwrap_or_default().to_string(),
                        line: b["line"].as_u64().unwrap_or(0),
                    }
                } else if cmd == "setFunctionBreakpoints" {
                    BpKind::Function {
                        name: field(b, "name")?.to_string(),
                    }
                } else {
                    BpKind::Instruction {
                        address: address(b, "instructionReference")?,
                    }
                };
                rules.push(Rule {
                    points,
                    spec: b.clone(),
                    id,
                    hits,
                    kind,
                });
                Ok(v)
            })();
            reply.push(item.unwrap_or_else(
                |e| json!({"verified":false,"line":b["line"],"message":e.to_string()}),
            ))
        }
        self.rules.insert(key, rules);
        self.prune()?;
        Ok(json!({"breakpoints":reply}))
    }
    /// 创建控制台断点/函数断点/地址断点并安装到 RSP，返回编号。
    pub(super) fn add_cli_rule(
        &mut self,
        kind: BpKind,
        points: Vec<u32>,
        key: String,
        spec: Value,
    ) -> Result<u32> {
        ensure!(!points.is_empty(), "no code location");
        let id = self
            .serial
            .checked_add(1)
            .context("breakpoint id overflow")?;
        self.serial = id;
        self.rules.entry(key).or_default().push(Rule {
            points: points.clone(),
            spec,
            id,
            hits: 0,
            kind: kind.clone(),
        });
        let result = (|| -> Result<()> {
            for &pc in &points {
                self.add_point(pc)?;
            }
            self.prune()?;
            Ok(())
        })();
        if let Err(e) = result {
            self.remove_rule_id_silent(id);
            let _ = self.prune();
            return Err(e);
        }
        if kind.emits_event() {
            self.notify_breakpoint(kind.event_body(id, "created", false));
        }
        Ok(id)
    }
    fn remove_rule_id_silent(&mut self, id: u32) -> Option<BpKind> {
        for rules in self.rules.values_mut() {
            if let Some(pos) = rules.iter().position(|r| r.id == id) {
                return Some(rules.remove(pos).kind);
            }
        }
        None
    }
    /// 删除编号对应的断点并通知前端；返回删掉的种类和同位置是否仍有断点。
    pub(super) fn remove_rule_id(&mut self, id: u32) -> Result<Option<(BpKind, bool)>> {
        let Some(kind) = self.remove_rule_id_silent(id) else {
            return Ok(None);
        };
        let still_present = self
            .rules
            .values()
            .flatten()
            .any(|r| r.kind.same_location(&kind));
        self.prune()?;
        if kind.emits_event() {
            self.notify_breakpoint(kind.event_body(id, "deleted", still_present));
        }
        Ok(Some((kind, still_present)))
    }
    /// `clear LOCATION`：删除某位置上的全部断点。
    pub(super) fn remove_rules_at(&mut self, kind: &BpKind) -> Result<Vec<u32>> {
        let ids: Vec<u32> = self
            .rules
            .values()
            .flatten()
            .filter(|r| r.kind.same_location(kind))
            .map(|r| r.id)
            .collect();
        let mut removed = vec![];
        for id in ids {
            if self.remove_rule_id(id)?.is_some() {
                removed.push(id);
            }
        }
        Ok(removed)
    }
    /// 无参数 `delete`：删除所有断点并通知前端，返回删除的编号。
    pub(super) fn clear_rules(&mut self) -> Result<Vec<u32>> {
        let all = std::mem::take(&mut self.rules);
        let mut ids = vec![];
        for rule in all.into_values().flatten() {
            ids.push(rule.id);
            if rule.kind.emits_event() {
                self.notify_breakpoint(rule.kind.event_body(rule.id, "deleted", false));
            }
        }
        self.prune()?;
        Ok(ids)
    }
    fn render_log(&mut self, mut s: &str) -> Result<String> {
        let mut out = String::new();
        ensure!(s.len() <= 2048, "log limit");
        for _ in 0..16 {
            let Some((prefix, rest)) = s.split_once('{') else {
                out.push_str(s);
                return Ok(out);
            };
            let (expr, tail) = rest.split_once('}').context("unclosed log expression")?;
            out.push_str(prefix);
            let val = self.expression(expr, 0)?;
            out.push_str(&format!("{:#x}", self.numeric(&val)?));
            s = tail
        }
        bail!("too many log expressions")
    }
    pub(super) fn hit(&mut self) -> Result<bool> {
        let pc = self.pc();
        let mut rules = vec![];
        for r in self
            .rules
            .values_mut()
            .flatten()
            .filter(|r| r.points.contains(&pc))
        {
            r.hits = r.hits.saturating_add(1);
            rules.push(r.clone());
        }
        let mut should_stop = rules.is_empty();
        for r in rules {
            let b = &r.spec;
            if !count(b["hitCondition"].as_str().unwrap_or(""), r.hits)? {
                continue;
            }
            if let Some(cond) = b["condition"].as_str().filter(|c| !c.is_empty()) {
                let value = self.expression(cond, 0)?;
                if self.numeric(&value)? == 0 {
                    continue;
                }
            }
            if let Some(log) = b["logMessage"].as_str().filter(|c| !c.is_empty()) {
                let msg = self.render_log(log)?;
                self.notice(&msg)
            } else {
                should_stop = true;
                self.hit_ids.push(r.id)
            }
        }
        Ok(should_stop)
    }
    pub(super) fn notice(&mut self, msg: &str) {
        self.events.push((
            "output",
            json!({"category":"console","output":format!("{msg}\n")}),
        ));
    }
    pub(super) fn queue_bp(&mut self, cmd: &str, a: &Value) -> Result<Value> {
        let source = a["source"]["path"].as_str().unwrap_or("");
        let key = format!("{cmd}:{source}");
        let entries = a["breakpoints"].as_array().context("breakpoints")?;
        ensure!(
            entries.len() <= 256 && self.deferred.len() < 128,
            "update limit"
        );
        self.deferred.insert(key, (cmd.to_owned(), a.clone()));
        Ok(
            json!({"breakpoints":entries.iter().map(|b|json!({"verified":false,"line":b["line"],"message":"binding on next halt"})).collect::<Vec<_>>()}),
        )
    }
    pub(super) fn flush_bp(&mut self) {
        for (_, (cmd, args)) in std::mem::take(&mut self.deferred) {
            match self.replace(&args, &cmd) {
                Ok(v) => {
                    let inputs = args["breakpoints"].as_array().cloned().unwrap_or_default();
                    for (i, mut bp) in v["breakpoints"]
                        .as_array()
                        .unwrap()
                        .clone()
                        .into_iter()
                        .enumerate()
                    {
                        if args["source"].is_object() {
                            bp["source"] = args["source"].clone()
                        }
                        // 运行中排队的函数断点在停机绑定失败（如函数不存在
                        // 或歧义）时，breakpoint 事件本身不会在控制台说明原因；
                        // 在这里明确输出，避免延迟断点被静默丢弃。
                        if cmd == "setFunctionBreakpoints"
                            && bp["verified"].as_bool() == Some(false)
                        {
                            let name = inputs
                                .get(i)
                                .and_then(|b| b["name"].as_str())
                                .unwrap_or("?");
                            let why = bp["message"]
                                .as_str()
                                .unwrap_or("function missing or ambiguous");
                            self.notice(&format!(
                                "Function breakpoint {name} could not be bound: {why}"
                            ));
                        }
                        self.events
                            .push(("breakpoint", json!({"reason":"changed","breakpoint":bp})));
                    }
                }
                Err(e) => self.notice(&format!("deferred breakpoint: {e}")),
            }
        }
    }

    /// DAP `setDataBreakpoints`：仅维护 DAP 请求的 watch 集合，控制台创建的
    /// watchpoint 继续保留，二者合并安装到 RSP。
    pub(super) fn watches(&mut self, a: &Value) -> Result<Value> {
        let mut keep = BTreeSet::new();
        let mut out = vec![];
        for b in a["breakpoints"].as_array().context("breakpoints")? {
            let res = (|| -> Result<()> {
                ensure!(
                    b["condition"].is_null() && b["hitCondition"].is_null(),
                    "conditions unsupported"
                );
                let (p, n) = self.watch_id(field(b, "dataId")?)?;
                let t = match b["accessType"].as_str().unwrap_or("write") {
                    "write" => 2,
                    "read" => 3,
                    "readWrite" => 4,
                    _ => bail!("invalid watch type"),
                };
                keep.insert((t, p, n));
                Ok(())
            })();
            out.push(match res {
                Ok(()) => json!({"verified":true}),
                Err(e) => json!({"verified":false,"message":e.to_string()}),
            });
        }
        let old = std::mem::replace(&mut self.dap_watch, keep);
        if let Err(e) = self.sync_watches() {
            self.dap_watch = old;
            if !self.c.lost && self.sync_watches().is_err() {
                self.blocked = true;
            }
            return Err(e);
        }
        Ok(json!({"breakpoints":out}))
    }
    pub(super) fn sync_watches(&mut self) -> Result<()> {
        let mut wanted = self.dap_watch.clone();
        for w in &self.cli_watches {
            wanted.insert((w.kind, w.addr, w.size));
        }
        let removed: Vec<(u8, u32, u32)> =
            self.watch.difference(&wanted).copied().collect::<Vec<_>>();
        let added: Vec<(u8, u32, u32)> =
            wanted.difference(&self.watch).copied().collect::<Vec<_>>();
        for (t, p, n) in removed {
            self.c.point(false, t, p, n)?;
            self.watch.remove(&(t, p, n));
        }
        for (t, p, n) in added {
            self.c.point(true, t, p, n)?;
            self.watch.insert((t, p, n));
        }
        self.watch = wanted;
        Ok(())
    }
    pub(super) fn clear_watches(&mut self) -> Result<()> {
        self.cli_watches.clear();
        self.dap_watch.clear();
        self.sync_watches()
    }
    pub(super) fn add_cli_watch(
        &mut self,
        expr: String,
        kind: u8,
        addr: u32,
        size: u32,
    ) -> Result<u32> {
        let id = self
            .serial
            .checked_add(1)
            .context("watchpoint id overflow")?;
        self.serial = id;
        self.cli_watches.push(CliWatch {
            id,
            expr: expr.clone(),
            kind,
            addr,
            size,
        });
        if let Err(e) = self.sync_watches() {
            self.cli_watches.retain(|w| w.id != id);
            let _ = self.sync_watches();
            return Err(e);
        }
        self.notify_watch_event(id, &expr, "created", false);
        Ok(id)
    }
    pub(super) fn remove_cli_watch(&mut self, id: u32) -> Result<Option<(String, bool)>> {
        let Some(pos) = self.cli_watches.iter().position(|w| w.id == id) else {
            return Ok(None);
        };
        let expr = self.cli_watches.remove(pos).expr;
        let still_present = self
            .cli_watches
            .iter()
            .any(|w| w.expr.trim() == expr.trim());
        self.sync_watches()?;
        self.notify_watch_event(id, &expr, "deleted", still_present);
        Ok(Some((expr, still_present)))
    }
    pub(super) fn remove_cli_watches_silent(&mut self, ids: &[u32]) -> Result<usize> {
        let before = self.cli_watches.len();
        self.cli_watches.retain(|w| !ids.contains(&w.id));
        if self.cli_watches.len() != before {
            self.sync_watches()?;
        }
        Ok(before - self.cli_watches.len())
    }
    pub(super) fn clear_cli_watches(&mut self) -> Result<Vec<u32>> {
        let watches = std::mem::take(&mut self.cli_watches);
        let mut ids = vec![];
        for w in watches {
            ids.push(w.id);
            self.notify_watch_event(w.id, &w.expr, "deleted", false);
        }
        self.sync_watches()?;
        Ok(ids)
    }
}
#[test]
fn hit_count() {
    assert!(count("%3", 6).unwrap());
    assert!(!count(">=3", 2).unwrap());
    assert!(count("0", 2).is_err())
}

#[test]
fn bp_kind_location_events_and_descriptions() {
    let src = BpKind::Source {
        path: String::from("/fw/fw.c"),
        line: 3,
    };
    assert_eq!(src.describe(), "/fw/fw.c:3");
    assert!(src.emits_event());
    assert!(src.same_location(&BpKind::Source {
        path: String::from("/fw/fw.c"),
        line: 3,
    }));
    assert!(!src.same_location(&BpKind::Source {
        path: String::from("/fw/fw.c"),
        line: 4,
    }));
    let created = src.event_body(5, "created", false);
    assert_eq!(created["change"], "created");
    assert_eq!(created["number"], 5);
    assert_eq!(created["watchpoint"], false);
    assert_eq!(created["stillPresent"], false);
    assert_eq!(created["path"], "/fw/fw.c");
    assert_eq!(created["line"], 3);

    let fun = BpKind::Function {
        name: String::from("start"),
    };
    assert_eq!(fun.describe(), "start");
    assert_eq!(fun.event_body(6, "deleted", true)["function"], "start");
    assert_eq!(fun.event_body(6, "deleted", true)["stillPresent"], true);

    // 指令断点不由编辑器显示，因此不发 croft/breakpoint 事件。
    let inst = BpKind::Instruction {
        address: 0x0800_0004,
    };
    assert_eq!(inst.describe(), "*0x08000004");
    assert!(!inst.emits_event());
    assert!(inst.same_location(&BpKind::Instruction {
        address: 0x0800_0004
    }));
    assert!(!inst.same_location(&src));
}
