use super::*;
use crate::locals::{Id, Location, Var};
use gimli::{self as g, EvaluationResult as E};
#[derive(Clone, Debug, Default)]
pub(super) struct Item {
    pub ty: Id,
    pub addr: Option<u32>,
    pub raw: Option<u64>,
    pub bits: Option<(u8, u8)>,
    pub pointer_to: Option<Id>,
}
impl Item {
    pub fn int(v: u64) -> Self {
        Self {
            raw: Some(v),
            ..Default::default()
        }
    }
    pub fn at(ty: Id, p: u32) -> Self {
        Self {
            ty,
            addr: Some(p),
            ..Default::default()
        }
    }
}
fn mask(n: usize) -> u64 {
    if n >= 64 { u64::MAX } else { (1u64 << n) - 1 }
}
pub(super) fn key(n: u16) -> String {
    match n {
        13 => "sp".into(),
        14 => "lr".into(),
        15 => "pc".into(),
        _ => format!("r{n}"),
    }
}

/// Registers 面板同时显示十六进制、十进制和按 4 位分组的 32 位二进制。
fn register_value(v: u32) -> String {
    let bits = (0..8)
        .rev()
        .map(|i| format!("{:04b}", (v >> (i * 4)) & 0xf))
        .collect::<Vec<_>>()
        .join("_");
    format!("{v:#010x} ({v}, {bits})")
}
pub(super) fn reg(r: &Regs, n: u16) -> Result<u32> {
    r.get(&key(n)).copied().context("register unavailable")
}
impl Session {
    fn fetch(&mut self, p: u32, n: usize) -> Result<u64> {
        ensure!((1..=8).contains(&n), "not a scalar");
        let mut b = [0; 8];
        b[..n].copy_from_slice(&self.read(p, n, false, false)?);
        Ok(u64::from_le_bytes(b))
    }
    fn locate(
        &mut self,
        l: &Location,
        frame: Option<&Location>,
        pc: u32,
        regs: &Regs,
    ) -> Result<Item> {
        let (_, _, b) = l
            .ranges
            .iter()
            .find(|(a, b, _)| (*a..*b).contains(&(pc as u64)))
            .context("no active DWARF location")?;
        let mut ev = g::Expression(g::EndianSlice::new(b, g::LittleEndian)).evaluation(l.enc);
        ev.set_max_iterations(4096);
        let mut next = ev.evaluate()?;
        for _ in 0..64 {
            next = match next {
                E::Complete => break,
                E::RequiresRegister { register, .. } => {
                    ev.resume_with_register(g::Value::Generic(reg(regs, register.0)? as u64))?
                }
                E::RequiresFrameBase => {
                    let v =
                        self.locate(frame.context("frame base unavailable")?, None, pc, regs)?;
                    ev.resume_with_frame_base(
                        v.raw.or(v.addr.map(u64::from)).context("frame base")?,
                    )?
                }
                E::RequiresCallFrameCfa => {
                    ev.resume_with_call_frame_cfa(self.cfa(pc, regs)? as u64)?
                }
                E::RequiresIndexedAddress { index, .. } => {
                    let off = index
                        .0
                        .checked_mul(4)
                        .and_then(|i| i.checked_add(l.addr_base))
                        .context("addrx overflow")?;
                    let b = self
                        .img
                        .debug_addr
                        .get(off..)
                        .and_then(|b| b.get(..4))
                        .context("bad addrx")?;
                    ev.resume_with_indexed_address(u32::from_le_bytes(b.try_into()?) as u64)?
                }
                E::RequiresRelocatedAddress(p) => ev.resume_with_relocated_address(p)?,
                E::RequiresMemory {
                    address,
                    size,
                    space: None,
                    ..
                } => ev.resume_with_memory(g::Value::Generic(
                    self.fetch(address.try_into()?, size as usize)?,
                ))?,
                _ => bail!("unsupported DWARF operation or missing entry data"),
            };
        }
        ensure!(matches!(next, E::Complete), "expression work limit");
        let parts = ev.result();
        ensure!(
            !parts.is_empty() && parts.len() <= 16,
            "invalid piece count"
        );
        let mut raw = 0;
        let mut shift = 0;
        for piece in &parts {
            let skip = piece.bit_offset.unwrap_or(0) as usize;
            let n = piece.size_in_bits.unwrap_or(64) as usize;
            ensure!(
                n > 0 && n <= 64 && shift <= 64 - n && skip <= 64 - n,
                "unsupported piece width"
            );
            let v = match piece.location {
                g::Location::Register { register } => reg(regs, register.0)? as u64,
                g::Location::Address { address }
                    if parts.len() == 1 && skip == 0 && piece.size_in_bits.is_none() =>
                {
                    return Ok(Item::at(0, address.try_into()?));
                }
                g::Location::Address { address } => {
                    self.fetch(address.try_into()?, (skip + n).div_ceil(8))?
                }
                g::Location::Value { value } => value.to_u64(u64::MAX)?,
                g::Location::Bytes { value } => {
                    let mut buf = [0; 8];
                    let bytes = value.slice();
                    ensure!(bytes.len() <= 8, "oversize literal");
                    buf[..bytes.len()].copy_from_slice(bytes);
                    u64::from_le_bytes(buf)
                }
                _ => bail!("piece unavailable"),
            };
            raw |= ((v >> skip) & mask(n)) << shift;
            shift += n;
        }
        Ok(Item::int(raw))
    }
    fn resolve(&mut self, v: &Var, frame: usize) -> Result<Item> {
        let (pc, r) = self.frame(frame)?;
        let mut item = if let Some(val) = v.constant {
            Item::int(val)
        } else {
            self.locate(&v.loc, v.base.as_ref(), pc, &r)?
        };
        item.ty = v.ty;
        Ok(item)
    }
    pub(super) fn lookup(&mut self, s: &str, frame: usize) -> Result<Item> {
        let (pc, r) = self.frame(frame)?;
        if let Some(n) = s.strip_prefix('$') {
            return Ok(Item::int(*r.get(n).context("register unavailable")? as u64));
        }
        let best = self
            .img
            .locals
            .vars
            .iter()
            .filter(|v| v.active(pc) && v.name == s)
            .map(|v| v.depth)
            .max();
        if let Some(depth) = best {
            let mut it = self
                .img
                .locals
                .vars
                .iter()
                .filter(|v| v.active(pc) && v.name == s && v.depth == depth);
            let v = it.next().unwrap().clone();
            ensure!(it.next().is_none(), "ambiguous symbol");
            return self.resolve(&v, frame);
        }
        if let Some(n) = r.get(s) {
            return Ok(Item::int(*n as u64));
        }
        if let Some(&[(p, n)]) = self.img.data.get(s).map(Vec::as_slice) {
            return Ok(Item::int(self.fetch(p, n.try_into()?)?));
        }
        let mut vals = self
            .img
            .locals
            .types
            .values()
            .flat_map(|t| t.enums.iter())
            .filter(|(_, name)| name.as_str() == s)
            .map(|(v, _)| *v);
        let a = vals.next().context("unknown identifier")?;
        ensure!(vals.all(|n| n == a), "ambiguous enumerator");
        Ok(Item::int(a as u64))
    }
    pub(super) fn numeric(&mut self, i: &Item) -> Result<u64> {
        let n = if i.ty == 0 {
            8
        } else {
            self.img.locals.size(i.ty).context("incomplete type")?
        };
        let (skip, bits) = i
            .bits
            .map(|(o, n)| (o as usize, n as usize))
            .unwrap_or((0, n.saturating_mul(8)));
        ensure!((1..=64).contains(&bits) && skip <= 64 - bits, "non scalar");
        let raw = if let Some(v) = i.raw {
            v
        } else {
            self.fetch(i.addr.context("no address")?, (bits + skip).div_ceil(8))?
        };
        let v = raw >> skip & mask(bits);
        if self.img.locals.ty(i.ty).is_some_and(|t| t.signed) && v & (1 << (bits - 1)) != 0 {
            Ok(v | !mask(bits))
        } else {
            Ok(v)
        }
    }
    pub(super) fn member(&self, i: &Item, name: &str) -> Result<Item> {
        let m = self
            .img
            .locals
            .ty(i.ty)
            .and_then(|t| t.members.iter().find(|m| m.name == name))
            .context("no such field")?;
        let mut field = Item::at(
            m.ty,
            i.addr
                .context("structure has no address")?
                .checked_add(m.offset)
                .context("member overflow")?,
        );
        field.bits = m.bits;
        Ok(field)
    }
    pub(super) fn element(&mut self, i: &Item, idx: i64) -> Result<Item> {
        let (base, ty) = if let Some(child) = i.pointer_to {
            (self.numeric(i)? as u32, child)
        } else {
            let t = self
                .img
                .locals
                .ty(i.ty)
                .context("expected pointer or array")?;
            let child = t.child;
            if let Some(n) = t.array {
                ensure!(idx >= 0 && (idx as usize) < n, "array index out of range");
                (i.addr.context("array address")?, child)
            } else {
                ensure!(t.pointer, "expected pointer");
                (self.numeric(i)?.try_into()?, child)
            }
        };
        ensure!(base != 0, "null pointer");
        let size = self
            .img
            .locals
            .size(ty)
            .filter(|n| *n > 0)
            .context("unknown element size")?;
        let off = idx
            .checked_mul(size.try_into()?)
            .context("index overflow")?;
        Ok(Item::at(
            ty,
            i64::from(base)
                .checked_add(off)
                .context("address overflow")?
                .try_into()?,
        ))
    }
    fn show(&mut self, name: &str, i: Item, eval: Option<&str>) -> Result<Value> {
        let ty = self.img.locals.ty(i.ty).cloned().unwrap_or_default();
        let mut reference = 0u32;
        let expandable;
        let text = if let Some(n) = ty.array {
            expandable = n > 0;
            format!("{}[{n}]", ty.name)
        } else if !ty.members.is_empty() {
            expandable = true;
            format!("{} {{…}}", ty.name)
        } else {
            let v = self.numeric(&i)?;
            let n = self.img.locals.size(i.ty).unwrap_or(4).clamp(1, 8);
            expandable = (ty.pointer || i.pointer_to.is_some()) && v != 0;
            if let Some(s) = ty.enums.get(&(v as i64)) {
                format!("{s} ({v})")
            } else if ty.float && n == 4 {
                format!("{}", f32::from_bits(v as u32))
            } else if ty.float && n == 8 {
                format!("{}", f64::from_bits(v))
            } else if ty.signed {
                format!("{} (0x{:x})", v as i64, v & mask(n * 8))
            } else {
                format!("0x{:0w$x}", v, w = n * 2)
            }
        };
        if expandable {
            ensure!(self.children.len() < 8192, "variable reference limit");
            self.next_ref = self.next_ref.checked_add(1).context("reference overflow")?;
            reference = self.next_ref;
            self.children
                .insert(reference, (i.clone(), eval.map(str::to_string)));
        }
        let mut v = json!({"name":name,"value":text,"type":ty.name,"variablesReference":reference});
        if let Some(expr) = eval {
            v["evaluateName"] = json!(expr);
        }
        if let Some(addr) = i.addr {
            v["memoryReference"] = json!(format!("{addr:#010x}"))
        }
        if let Some(n) = ty.array {
            v["indexedVariables"] = json!(n)
        }
        Ok(v)
    }
    pub(super) fn frame(&self, index: usize) -> Result<(u32, Regs)> {
        if index == 0 {
            return Ok((self.pc(), self.regs.clone()));
        }
        self.frames
            .get(index)
            .cloned()
            .context("missing or stale frame")
    }
    pub(super) fn scopes(&self, a: &Value) -> Result<Value> {
        let depth = u32::try_from(a["frameId"].as_u64().context("frame id")?)?
            .checked_sub(self.epoch)
            .context("stale frame")?;
        self.frame(depth as usize)?;
        let base = self.epoch + depth * 4;
        Ok(
            json!({"scopes":[{"name":"Registers","variablesReference":base,"expensive":false},{"name":"Locals","variablesReference":base+1,"expensive":false},{"name":"Globals / Statics","variablesReference":base+2,"expensive":true}]}),
        )
    }
    pub(super) fn variables(&mut self, a: &Value) -> Result<Value> {
        let id = u32::try_from(a["variablesReference"].as_u64().context("reference")?)?;
        let start = a["start"].as_u64().unwrap_or(0) as usize;
        let limit = a["count"]
            .as_u64()
            .filter(|v| *v > 0)
            .unwrap_or(128)
            .min(256) as usize;
        let mut vars = vec![];
        if let Some((item, parent_eval)) = self.children.get(&id).cloned() {
            let t = self.img.locals.ty(item.ty).cloned().unwrap_or_default();
            let total = t.array.unwrap_or_else(|| t.members.len().max(1));
            for idx in (0..total).skip(start).take(limit) {
                let (name, result, eval) = if t.array.is_some() {
                    let name = format!("[{idx}]");
                    let eval = parent_eval.as_deref().map(|p| format!("{p}[{idx}]"));
                    (name, self.element(&item, idx as i64), eval)
                } else if t.members.is_empty() {
                    let eval = parent_eval.as_deref().map(|p| format!("(*{p})"));
                    ("*".to_string(), self.element(&item, 0), eval)
                } else {
                    let n = &t.members[idx].name;
                    let eval = parent_eval.as_deref().map(|p| format!("{p}.{n}"));
                    (n.clone(), self.member(&item, n), eval)
                };
                vars.push(
                    result
                        .and_then(|i| self.show(&name, i, eval.as_deref()))
                        .unwrap_or_else(|e| missing(&name, eval.as_deref(), e)),
                );
            }
        } else {
            let offset = id.checked_sub(self.epoch).context("stale handle")?;
            ensure!(offset < 1024, "stale handle");
            let frame = (offset / 4) as usize;
            let (pc, r) = self.frame(frame)?;
            match offset % 4 {
                0 => {
                    for (name, v) in r.iter().skip(start).take(limit) {
                        vars.push(
                            json!({"name":name,"value":register_value(*v),"variablesReference":0}),
                        )
                    }
                }
                1 | 2 => {
                    let globals = offset % 4 == 2;
                    let items = self
                        .img
                        .locals
                        .vars
                        .iter()
                        .filter(|v| v.global == globals && v.active(pc))
                        .skip(start)
                        .take(limit)
                        .cloned()
                        .collect::<Vec<_>>();
                    for v in items {
                        // Globals / Statics 的变量名即可作为 watch 表达式；
                        // Locals 保持原样，避免改变其菜单项。
                        let eval = globals.then_some(v.name.as_str());
                        vars.push(
                            self.resolve(&v, frame)
                                .and_then(|i| self.show(&v.name, i, eval))
                                .unwrap_or_else(|e| missing(&v.name, eval, e)),
                        )
                    }
                }
                _ => bail!("bad reference"),
            }
        }
        Ok(json!({"variables":vars}))
    }
    pub(super) fn evaluate_value(&mut self, a: &Value) -> Result<Value> {
        let frame = u32::try_from(a["frameId"].as_u64().unwrap_or(self.epoch as u64))?
            .checked_sub(self.epoch)
            .context("stale frame")? as usize;
        self.frame(frame)?;
        let s = field(a, "expression")?.trim();
        if a["context"] == "repl"
            && (s.starts_with("/m3 ")
                || matches!(s, "monitor version" | "fault" | "disasm")
                || s.starts_with("x "))
        {
            let text = if let Some(cmd) = s.strip_prefix("/m3 ") {
                self.view(cmd)?
            } else {
                self.evaluate(s, true)?
            };
            return Ok(json!({"result":text,"variablesReference":0}));
        }
        let item = self.expression(s, frame)?;
        let mut v = self.show(s, item, None)?;
        v["result"] = v["value"].take();
        Ok(v)
    }
}
fn missing(n: &str, eval: Option<&str>, e: anyhow::Error) -> Value {
    let mut v = json!({"name":n,"value":format!("<unavailable: {e}>"),"variablesReference":0});
    if let Some(expr) = eval {
        v["evaluateName"] = json!(expr);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::register_value;

    #[test]
    fn register_value_shows_hex_decimal_and_grouped_binary() {
        assert_eq!(
            register_value(0),
            "0x00000000 (0, 0000_0000_0000_0000_0000_0000_0000_0000)"
        );
        assert_eq!(
            register_value(0x0100_0000),
            "0x01000000 (16777216, 0000_0001_0000_0000_0000_0000_0000_0000)"
        );
        assert_eq!(
            register_value(0xffff_fff0),
            "0xfffffff0 (4294967280, 1111_1111_1111_1111_1111_1111_1111_0000)"
        );
    }

    #[test]
    fn missing_variable_keeps_evaluate_name_for_globals_watch_menu() {
        let with = super::missing("g_in", Some("g_in"), anyhow::anyhow!("unreadable"));
        assert_eq!(with["evaluateName"], "g_in");
        assert!(with["value"].as_str().unwrap().contains("unavailable"));
        let locals = super::missing("x", None, anyhow::anyhow!("unreadable"));
        assert!(locals.get("evaluateName").is_none());
    }
}
