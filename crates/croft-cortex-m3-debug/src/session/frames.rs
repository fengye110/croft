//! Physical frames. Use a reconstructed entry CFA for exception returns on MSP.
use super::{
    values::{key, reg},
    *,
};
fn add(v: u32, n: i64) -> Result<u32> {
    v.checked_add_signed(n.try_into()?)
        .context("address overflow")
}
fn exception(lr: u32) -> bool {
    matches!(lr, 0xfffffff1 | 0xfffffff9 | 0xfffffffd)
}
fn decode_frame(bytes: &[u8], base: u32, lr: u32) -> Result<Regs> {
    ensure!(
        exception(lr) && base.is_multiple_of(4) && bytes.len() == 32,
        "invalid exception frame"
    );
    let mut r = Regs::new();
    for (k, b) in ["r0", "r1", "r2", "r3", "r12", "lr", "pc", "xpsr"]
        .iter()
        .zip(bytes.chunks_exact(4))
    {
        r.insert(k.to_string(), u32::from_le_bytes(b.try_into()?));
    }
    let psr = r["xpsr"];
    ensure!(
        psr & (1 << 24) != 0 && r["pc"] & 1 == 0,
        "invalid stacked Thumb state"
    );
    ensure!(
        (psr & 511 != 0) == (lr == 0xfffffff1),
        "stacked IPSR conflicts with EXC_RETURN"
    );
    let sp = base
        .checked_add(32 + ((psr >> 9) & 1) * 4)
        .context("stack overflow")?;
    r.insert("sp".into(), sp);
    r.insert(if lr == 0xfffffffd { "psp" } else { "msp" }.into(), sp);
    Ok(r)
}
impl Session {
    pub(super) fn cfa(&self, pc: u32, r: &Regs) -> Result<u32> {
        let mut df = gimli::DebugFrame::new(&self.img.cfi, gimli::LittleEndian);
        df.set_address_size(4);
        let mut ctx = gimli::UnwindContext::new();
        let row = df.unwind_info_for_address(
            &Default::default(),
            &mut ctx,
            pc as u64,
            gimli::DebugFrame::cie_from_offset,
        )?;
        let CfaRule::RegisterAndOffset { register, offset } = row.cfa() else {
            bail!("complex CFA")
        };
        add(reg(r, register.0)?, *offset)
    }
    fn unwind(
        &mut self,
        pc: u32,
        r: &Regs,
        allow_live_lr: bool,
        handler: bool,
    ) -> Result<(Regs, bool)> {
        let mut df = gimli::DebugFrame::new(&self.img.cfi, gimli::LittleEndian);
        df.set_address_size(4);
        let mut ctx = gimli::UnwindContext::new();
        let row = df.unwind_info_for_address(
            &Default::default(),
            &mut ctx,
            pc as u64,
            gimli::DebugFrame::cie_from_offset,
        );
        let mut next = Regs::new();
        if let Ok(row) = row {
            let cfa = self.cfa(pc, r)?;
            ensure!(cfa % 4 == 0 && cfa >= reg(r, 13)?, "invalid CFA");
            next.insert("sp".into(), cfa);
            let mut reads = vec![];
            for n in (4..12).chain([14]) {
                let k = key(n);
                let v = match row.register(Register(n)) {
                    RegisterRule::Offset(o) => {
                        reads.push((k, add(cfa, o)?));
                        continue;
                    }
                    RegisterRule::ValOffset(o) => Some(add(cfa, o)?),
                    RegisterRule::Register(other) => reg(r, other.0).ok(),
                    RegisterRule::SameValue => reg(r, n).ok(),
                    RegisterRule::Undefined if n != 14 || allow_live_lr => reg(r, n).ok(),
                    _ => None,
                };
                if let Some(v) = v {
                    next.insert(k, v);
                }
            }
            for (k, addr) in reads {
                next.insert(k, self.stack_word(addr)?);
            }
        } else if handler && self.img.funcs.contains_key(&pc) && exception(reg(r, 14)?) {
            next = r.clone()
        } else {
            next = self.ehabi(pc, r)?;
        }
        let lr = reg(&next, 14)?;
        if exception(lr) {
            ensure!(handler, "EXC_RETURN outside handler");
            // Stack errors invalidate the recovery even if the words resemble a frame.
            let cfsr = self.c.word(0xe000ed28)?;
            ensure!(cfsr & 0x1818 == 0, "exception stacking/unstacking error");
            let base = if lr == 0xfffffffd {
                *r.get("psp").context("PSP unavailable")?
            } else {
                reg(&next, 13)?
            };
            let mut saved = decode_frame(&self.read(base, 32, false, true)?, base, lr)?;
            for n in 4..12 {
                if let Some(v) = next.get(&key(n)) {
                    saved.insert(key(n), *v);
                }
            }
            if lr == 0xfffffff1
                && let Some(v) = r.get("psp")
            {
                saved.insert("psp".into(), *v);
            }
            ensure!(
                self.img.code.contains_key(&saved["pc"]),
                "stacked PC outside ELF"
            );
            return Ok((saved, true));
        }
        ensure!(
            lr & 1 == 1 && self.img.code.contains_key(&(lr & !1)),
            "invalid return address {lr:#010x}"
        );
        next.insert("pc".into(), lr & !1);
        next.remove("lr");
        if handler && let Some(v) = r.get("psp") {
            next.insert("psp".into(), *v);
        }
        Ok((next, false))
    }
    pub(super) fn stack(&mut self) -> Result<Value> {
        let mut frames = vec![];
        self.frames.clear();
        self.stack_end.clear();
        let mut r = self.regs.clone();
        let mut seen = BTreeSet::new();
        let mut handler = r["xpsr"] & 511 != 0;
        let mut exact = true;
        let mut exceptions = 0;
        for depth in 0..self.max_frames {
            let pc = reg(&r, 15)? & !1;
            let lookup = if exact { pc } else { pc.saturating_sub(1) };
            if !seen.insert((pc, r.get("sp").copied(), handler)) {
                self.stack_end = "repeated frame".into();
                break;
            }
            let mut name = self.img.function(lookup);
            if depth > 0 && exact {
                name = format!("[exception return] {name}")
            }
            self.frames.push((lookup, r.clone()));
            let mut f = json!({"id":self.epoch+depth,"name":name,"line":0,"column":0,"instructionPointerReference":format!("{pc:#010x}")});
            if let Some((p, line)) = self.img.line(lookup) {
                f["source"] = json!({"path":p,"name":p.file_name().and_then(|s|s.to_str())});
                f["line"] = json!(line);
                f["column"] = json!(1)
            }
            frames.push(f);
            match self.unwind(lookup, &r, exact, handler) {
                Ok((up, restored)) => {
                    r = up;
                    exact = restored;
                    if restored {
                        handler = r["xpsr"] & 511 != 0;
                        exceptions += 1;
                        if exceptions > 8 {
                            break;
                        }
                    }
                }
                Err(e) => {
                    self.stack_end = e.to_string();
                    break;
                }
            }
        }
        Ok(json!({"totalFrames":frames.len(),"stackFrames":frames}))
    }
    pub(super) fn stack_page(&mut self, a: &Value) -> Result<Value> {
        let mut v = self.stack()?;
        let start = a["startFrame"].as_u64().unwrap_or(0) as usize;
        let count = a["levels"].as_u64().filter(|n| *n > 0).unwrap_or(256) as usize;
        v["stackFrames"] = Value::Array(
            v["stackFrames"]
                .as_array()
                .unwrap()
                .iter()
                .skip(start)
                .take(count)
                .cloned()
                .collect(),
        );
        Ok(v)
    }
}
#[test]
fn exc_return() {
    for lr in [0xfffffff1u32, 0xfffffff9, 0xfffffffd] {
        for pad in [0u32, 1] {
            let mut b = [0; 32];
            let x = 0x1000000u32 | (pad << 9) | if lr == 0xfffffff1 { 3 } else { 0 };
            b[28..].copy_from_slice(&x.to_le_bytes());
            assert_eq!(
                decode_frame(&b, 0x20000000, lr).unwrap()["sp"],
                0x20000020 + pad * 4
            );
            b[31] = 0;
            assert!(decode_frame(&b, 0x20000000, lr).is_err());
        }
    }
    assert!(decode_frame(&[0; 32], 0, 0xffffffe1).is_err());
}
