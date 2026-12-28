use super::*;
#[derive(Clone)]
pub(super) struct Rule {
    pub points: Vec<u32>,
    pub spec: Value,
    pub id: u32,
    pub hits: u64,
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
        self.c.ok(&format!("Z{},{pc:x},{k}", self.bp_type))?;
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
        let mut wanted = BTreeSet::new();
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
                let mut group = vec![];
                for &pc in &points {
                    group.push(self.add_point(pc)?);
                }
                wanted.extend(group);
                let prior = self
                    .rules
                    .get(&key)
                    .and_then(|v| v.iter().find(|r| &r.spec == b && r.points == points));
                let (id, hits) = if let Some(r) = prior {
                    (r.id, r.hits)
                } else {
                    self.serial += 1;
                    (self.serial, 0)
                };
                let mut v = json!({"verified":true,"id":id,"instructionReference":format!("{:#010x}",points[0])});
                if let Some(line) = line {
                    v["line"] = json!(line)
                }
                if points.len() > 1 {
                    v["message"] = json!(format!("{} locations", points.len()))
                }
                rules.push(Rule {
                    points,
                    id,
                    spec: b.clone(),
                    hits,
                });
                Ok(v)
            })();
            reply.push(item.unwrap_or_else(
                |e| json!({"verified":false,"line":b["line"],"message":e.to_string()}),
            ))
        }
        self.owners.insert(key.clone(), wanted);
        self.rules.insert(key, rules);
        self.prune()?;
        Ok(json!({"breakpoints":reply}))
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
        ))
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
}
#[test]
fn hit_count() {
    assert!(count("%3", 6).unwrap());
    assert!(!count(">=3", 2).unwrap());
    assert!(count("0", 2).is_err())
}
