use anyhow::{Context, Result, ensure};
use object::{Object, ObjectSection, ObjectSegment, ObjectSymbol};
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf};
use yaxpeax_arch::{Decoder, U8Reader};
pub struct LoadSegment {
    pub addr: u32,
    pub size: u64,
    pub data: Vec<u8>,
}
pub struct Image {
    pub entry: u32,
    pub load: Vec<LoadSegment>,
    pub initial_sp: Option<u32>,
    pub ehabi: BTreeMap<u32, Vec<u8>>,
    pub locals: crate::locals::Index,
    pub code: BTreeMap<u32, Vec<u8>>,
    pub lines: BTreeMap<u32, Option<(PathBuf, u64)>>,
    pub funcs: BTreeMap<u32, (String, u64)>,
    pub data: BTreeMap<String, Vec<(u32, u64)>>,
    pub cfi: Vec<u8>,
    pub debug_addr: Vec<u8>,
}
fn width(b: &[u8]) -> usize {
    if b[1] >> 3 >= 29 { 4 } else { 2 }
}
pub fn instruction_len(b: &[u8]) -> usize {
    if b.len() < 2 {
        b.len()
    } else {
        width(b).min(b.len())
    }
}
pub fn dis(b: &[u8]) -> String {
    if b.len() < 2 {
        return "<unknown>".into();
    }
    let mut reader = U8Reader::new(b);
    let result: Result<yaxpeax_arm::armv7::Instruction, _> =
        yaxpeax_arm::armv7::InstDecoder::default_thumb().decode(&mut reader);
    result
        .map(|i| i.to_string())
        .unwrap_or_else(|_| "<unknown>".into())
}
impl Image {
    pub fn load(path: &str, map: &Value) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        let elf = object::File::parse(&*bytes)?;
        ensure!(
            matches!(elf, object::File::Elf32(_))
                && elf.is_little_endian()
                && elf.architecture() == object::Architecture::Arm
                && elf.kind() == object::ObjectKind::Executable,
            "expected little-endian ARM ELF32 executable"
        );
        if let object::FileFlags::Elf { e_flags, .. } = elf.flags() {
            ensure!(e_flags & 0x400 == 0, "hard-float ABI not supported")
        }
        let entry =
            u32::try_from(elf.entry()).context("entry point outside 32-bit address space")?;
        let mut load = Vec::new();
        let mut total = 0u64;
        for segment in elf.segments() {
            let addr = u32::try_from(segment.address())
                .context("load segment outside 32-bit address space")?;
            let size = segment.size();
            ensure!(size > 0, "empty load segment");
            let data = segment.data()?.to_vec();
            ensure!(
                data.len() as u64 <= size,
                "load segment data exceeds memory size"
            );
            ensure!(
                addr as u64 + size <= 1 << 32,
                "load segment overflows address space"
            );
            total = total.checked_add(size).context("load size overflow")?;
            ensure!(total <= 64 << 20, "load segments too large");
            load.push(LoadSegment { addr, size, data });
        }
        ensure!(!load.is_empty(), "ELF has no loadable segments");
        load.sort_by_key(|segment| segment.addr);
        ensure!(
            load.windows(2)
                .all(|pair| pair[0].addr as u64 + pair[0].size <= pair[1].addr as u64),
            "overlapping load segments"
        );
        // Cortex-M 向量表首字为初始 SP，第二字为 Thumb 复位入口；只有
        // 与 ELF 入口吻合时才把它当作初始栈顶。
        let initial_sp = load.first().and_then(|segment| {
            let head = segment.data.get(..8)?;
            let sp = u32::from_le_bytes(head[..4].try_into().ok()?);
            let reset = u32::from_le_bytes(head[4..].try_into().ok()?);
            ((reset & 1) == 1 && (reset & !1) == (entry & !1)).then_some(sp)
        });
        let mut funcs = BTreeMap::new();
        let mut data: BTreeMap<String, Vec<(u32, u64)>> = BTreeMap::new();
        let mut marks = BTreeMap::new();
        for s in elf.symbols().filter(|s| s.is_definition()) {
            let Ok(name) = s.name() else { continue };
            let a = s.address() as u32;
            match name.split('.').next() {
                Some("$d" | "$a") => {
                    marks.insert(a, false);
                    continue;
                }
                Some("$t") => {
                    marks.insert(a, true);
                    continue;
                }
                _ => (),
            }
            if s.kind() == object::SymbolKind::Text {
                funcs.insert(a & !1, (name.to_owned(), s.size()));
            }
            if s.kind() == object::SymbolKind::Data {
                data.entry(name.into()).or_default().push((a, s.size()));
            }
        }
        let mut code = BTreeMap::new();
        for section in elf
            .sections()
            .filter(|s| s.kind() == object::SectionKind::Text)
        {
            let b = section.data()?;
            ensure!(
                section.address() + b.len() as u64 <= 1 << 32 && section.address() % 2 == 0,
                "invalid code range"
            );
            let mut i = 0;
            let mut active = true;
            while i + 2 <= b.len() {
                let a = (section.address() + i as u64) as u32;
                if let Some(t) = marks.get(&a) {
                    active = *t
                }
                if !active {
                    i += 2;
                    continue;
                }
                let w = width(&b[i..]);
                if i + w > b.len() {
                    break;
                }
                ensure!(
                    code.len() < 2_000_000 && code.insert(a, b[i..i + w].to_vec()).is_none(),
                    "overlapping or oversized code"
                );
                i += w;
            }
        }
        ensure!(!code.is_empty(), "no executable Thumb section");
        let section = |name: &str| -> Result<&[u8]> {
            Ok(match elf.section_by_name(name) {
                Some(s) => s.data()?,
                None => &[],
            })
        };
        let dwarf = gimli::Dwarf::load(|id| -> Result<_> {
            Ok(gimli::EndianSlice::new(
                section(id.name())?,
                gimli::LittleEndian,
            ))
        })?;
        let mut locals = crate::locals::Index::default();
        let mut lines = BTreeMap::new();
        let mut iter = dwarf.units();
        while let Some(h) = iter.next()? {
            let unit = dwarf.unit(h)?;
            ensure!(
                unit.encoding().address_size == 4,
                "unexpected DWARF address size"
            );
            crate::locals::index(&dwarf, &unit, &mut locals)?;
            let Some(prog) = unit.line_program.clone() else {
                continue;
            };
            let mut rows = prog.rows();
            while let Some((head, row)) = rows.next_row()? {
                let Ok(pc) = u32::try_from(row.address()) else {
                    continue;
                };
                if row.end_sequence() {
                    lines.entry(pc).or_insert(None);
                    continue;
                }
                let (Some(file), Some(line)) = (row.file(head), row.line()) else {
                    continue;
                };
                let mut p = PathBuf::new();
                if let Some(d) = unit.comp_dir {
                    p.push(d.to_string_lossy().as_ref())
                }
                if let Some(d) = file.directory(head) {
                    p.push(dwarf.attr_string(&unit, d)?.to_string_lossy().as_ref())
                }
                p.push(
                    dwarf
                        .attr_string(&unit, file.path_name())?
                        .to_string_lossy()
                        .as_ref(),
                );
                if let Some(m) = map.as_object()
                    && let Some((k, v)) = m
                        .iter()
                        .filter(|(k, _)| p.starts_with(k))
                        .max_by_key(|(k, _)| k.len())
                {
                    p = PathBuf::from(v.as_str().context("invalid sourceFileMap")?)
                        .join(p.strip_prefix(k)?);
                }
                if p.is_file() {
                    p = p.canonicalize()?;
                }
                if row.is_stmt() {
                    lines.insert(pc, Some((p, line.get())));
                }
            }
        }
        locals.resolve_declarations();
        Ok(Self {
            entry,
            load,
            initial_sp,
            locals,
            code,
            lines,
            funcs,
            data,
            cfi: section(".debug_frame")?.to_vec(),
            ehabi: crate::session::ehabi::table(
                elf.section_by_name(".ARM.exidx")
                    .map_or(0, |v| v.address() as u32),
                section(".ARM.exidx")?,
                elf.section_by_name(".ARM.extab")
                    .map_or(0, |v| v.address() as u32),
                section(".ARM.extab")?,
            ),
            debug_addr: section(".debug_addr")?.to_vec(),
        })
    }
    pub fn line(&self, pc: u32) -> Option<&(PathBuf, u64)> {
        self.lines.range(..=pc).next_back()?.1.as_ref()
    }
    pub fn function(&self, pc: u32) -> String {
        if let Some((&start, (name, len))) = self.funcs.range(..=pc).next_back()
            && (start == pc || u64::from(pc - start) < *len)
        {
            return name.clone();
        }
        format!("{pc:#010x}")
    }
    pub fn source(&self, path: &str, line: u64) -> Result<(Vec<u32>, u64)> {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
        let mut per_line: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
        for (&pc, v) in &self.lines {
            if let Some((f, l)) = v
                && *f == path
                && self.code.contains_key(&pc)
            {
                per_line.entry(*l).or_default().push(pc)
            }
        }
        if let Some(v) = per_line.get(&line) {
            return Ok((v.clone(), line));
        }
        let before = per_line
            .range(..line)
            .next_back()
            .context("no enclosing statement")?
            .1;
        let (&after, v) = per_line
            .range(line..)
            .next()
            .context("no executable line")?;
        ensure!(
            after - line <= 5
                && before.len() == 1
                && v.len() == 1
                && before[0] < v[0]
                && self.function(before[0]) == self.function(v[0])
                && self.lines.range(before[0]..v[0]).all(|(_, r)| r.is_some()),
            "no unambiguous statement in function"
        );
        Ok((v.clone(), after))
    }
}
#[test]
fn load_segments_and_entry() -> Result<()> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fw.elf");
    let img = Image::load(path, &serde_json::json!({}))?;
    assert_eq!(img.entry, 0x0800_0019);
    assert_eq!(
        img.load
            .iter()
            .map(|s| (s.addr, s.size, s.data.len()))
            .collect::<Vec<_>>(),
        vec![
            (0x0001_0000, 0x114, 0x114),
            (0x0800_0000, 0x2e, 0x2e),
            (0x0801_0030, 0x18, 0x18),
            (0x0802_0048, 4, 0),
        ]
    );
    assert_eq!(&img.load[1].data[..4], &[0x81, 0xb0, 0x00, 0x90]);
    assert_eq!(img.initial_sp, None);
    Ok(())
}

#[test]
fn thumb() {
    assert_eq!(width(&[0, 0xf0]), 4);
    assert_eq!(width(&[0, 0xbf]), 2);
    assert_eq!(instruction_len(&[]), 0);
    assert_eq!(instruction_len(&[0]), 1);
    assert_eq!(instruction_len(&[0, 0xbf]), 2);
    assert_eq!(instruction_len(&[0, 0xf0]), 2);
    assert_eq!(instruction_len(&[0, 0xf0, 0, 0]), 4);
    assert!(dis(&[0, 0xbf]).contains("nop"));
    assert_eq!(dis(&[]), "<unknown>");
    assert_eq!(dis(&[0]), "<unknown>");
}
