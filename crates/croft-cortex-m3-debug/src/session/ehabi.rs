//! ARM EHABI compact integer-only records, never execute target personality routines.
use super::{
    values::{key, reg},
    *,
};
fn prel(place: u32, w: u32) -> Option<u32> {
    place.checked_add_signed(((w << 1) as i32) >> 1)
}
pub(crate) fn table(
    base: u32,
    entries: &[u8],
    ext_base: u32,
    ext: &[u8],
) -> BTreeMap<u32, Vec<u8>> {
    let mut result = BTreeMap::new();
    for (n, pair) in entries.chunks_exact(8).enumerate() {
        let Some(p) = base.checked_add((n * 8) as u32) else {
            break;
        };
        let Some(a) = prel(p, u32::from_le_bytes(pair[..4].try_into().unwrap())) else {
            continue;
        };
        let w = u32::from_le_bytes(pair[4..].try_into().unwrap());
        let bytes = result.entry(a).or_insert_with(Vec::new);
        if w == 1 {
            continue;
        }
        let op = w.to_be_bytes();
        if op[0] == 0x80 {
            bytes.extend_from_slice(&op[1..]);
            continue;
        }
        if w >> 31 != 0 {
            continue;
        }
        let Some(off) = p
            .checked_add(4)
            .and_then(|v| prel(v, w))
            .and_then(|v| v.checked_sub(ext_base))
        else {
            continue;
        };
        let Some(rec) = ext.get(off as usize..) else {
            continue;
        };
        if rec.len() < 4 {
            continue;
        }
        match rec[3] {
            0x80 => bytes.extend([rec[2], rec[1], rec[0]]),
            0x81 | 0x82 => {
                let n = rec[2] as usize;
                if n > 16 || rec.len() < 4 + n * 4 {
                    continue;
                }
                bytes.extend([rec[1], rec[0]]);
                for w in rec[4..4 + n * 4].chunks_exact(4) {
                    bytes.extend(w.iter().rev())
                }
            }
            _ => (),
        }
    }
    result
}
impl Session {
    pub(super) fn ehabi(&mut self, pc: u32, r: &Regs) -> Result<Regs> {
        let (&start, ops) = self
            .img
            .ehabi
            .range(..=pc)
            .next_back()
            .context("no EHABI entry")?;
        ensure!(
            pc > start && !ops.is_empty(),
            "EHABI cantunwind or unsafe function entry"
        );
        let ops = ops.clone();
        let mut it = ops.into_iter();
        let mut sp = reg(r, 13)?;
        let mut out = r.clone();
        out.remove("pc");
        while let Some(op) = it.next() {
            let mask: u16 = match op {
                0..=63 => {
                    sp = sp
                        .checked_add((op as u32 + 1) * 4)
                        .context("vsp overflow")?;
                    continue;
                }
                64..=127 => {
                    sp = sp
                        .checked_sub(((op & 63) as u32 + 1) * 4)
                        .context("vsp underflow")?;
                    continue;
                }
                0x80..=0x8f => {
                    let m = (((op & 15) as u16) << 8) | it.next().context("mask")? as u16;
                    ensure!(m != 0, "refuse unwind");
                    m << 4
                }
                0x90..=0x9f => {
                    ensure!(!matches!(op, 0x9d | 0x9f), "reserved VSP");
                    sp = reg(&out, (op & 15) as u16)?;
                    continue;
                }
                0xa0..=0xaf => {
                    (((2u16 << (op & 7)) - 1) << 4) | if op & 8 != 0 { 1 << 14 } else { 0 }
                }
                0xb0 => break,
                0xb1 => {
                    let b = it.next().context("mask")?;
                    ensure!((1..16).contains(&b), "invalid r0-r3 mask");
                    b as u16
                }
                0xb2 => {
                    let mut n = 0;
                    for shift in [0, 7, 14, 21] {
                        let b = it.next().context("LEB128")?;
                        n |= ((b & 127) as u32) << shift;
                        if b < 128 {
                            break;
                        }
                        ensure!(shift < 21, "VSP increment too large");
                    }
                    sp = sp.checked_add(0x204 + n * 4).context("stack overflow")?;
                    continue;
                }
                _ => bail!("unsupported EHABI opcode {op:#x}"),
            };
            let mut loaded_sp = None;
            for i in 0..16 {
                if mask & (1 << i) != 0 {
                    ensure!(sp % 4 == 0, "unaligned VSP");
                    let v = self.stack_word(sp)?;
                    sp = sp.checked_add(4).context("stack overflow")?;
                    if i == 13 {
                        loaded_sp = Some(v)
                    } else {
                        out.insert(key(i), v);
                    }
                }
            }
            sp = loaded_sp.unwrap_or(sp);
        }
        ensure!(sp % 4 == 0 && sp >= reg(r, 13)?, "invalid VSP");
        if let Some(v) = out.remove("pc") {
            out.insert("lr".into(), v);
        }
        out.insert("sp".into(), sp);
        out.retain(|k, _| !matches!(k.as_str(), "r0" | "r1" | "r2" | "r3" | "r12" | "xpsr"));
        Ok(out)
    }
}
#[test]
fn compact() {
    let m = table(0x8001000, &[0, 240, 255, 127, 176, 168, 1, 128], 0, &[]);
    assert_eq!(m[&0x8000000], vec![1, 168, 176]);
}
