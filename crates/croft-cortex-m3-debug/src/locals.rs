//! Owned DWARF index. Keys are absolute .debug_info offsets, including the CU base.
use anyhow::{Result, ensure};
use gimli::{self as g, AttributeValue as A};
use std::collections::BTreeMap;
type R<'a> = g::EndianSlice<'a, g::LittleEndian>;
pub type Id = usize;
#[derive(Clone, Default)]
pub struct Type {
    pub name: String,
    pub size: usize,
    pub signed: bool,
    pub float: bool,
    pub pointer: bool,
    pub array: Option<usize>,
    pub child: Id,
    pub alias: bool,
    pub members: Vec<Member>,
    pub enums: BTreeMap<i64, String>,
}
#[derive(Clone)]
pub struct Member {
    pub name: String,
    pub ty: Id,
    pub offset: u32,
    pub bits: Option<(u8, u8)>,
}
#[derive(Clone)]
pub struct Location {
    pub enc: g::Encoding,
    pub addr_base: usize,
    pub ranges: Vec<(u64, u64, Vec<u8>)>,
}
#[derive(Clone)]
pub struct Var {
    pub name: String,
    pub ty: Id,
    pub scope: Vec<g::Range>,
    pub depth: isize,
    pub loc: Location,
    pub base: Option<Location>,
    pub constant: Option<u64>,
    pub global: bool,
}
impl Var {
    pub fn active(&self, pc: u32) -> bool {
        self.global
            || self
                .scope
                .iter()
                .any(|r| (r.begin..r.end).contains(&(pc as u64)))
    }
}
#[derive(Clone)]
struct Declaration {
    name: String,
    ty: Id,
}

/// 只有 `DW_AT_specification` / `DW_AT_abstract_origin` 回指声明的变量定义
/// DIE：名字和类型保存在声明 DIE 里，等所有编译单元扫描完后回填。
struct PendingVar {
    key: Id,
    origin: Id,
    ty: Id,
    global: bool,
    depth: isize,
    scope: Vec<g::Range>,
    loc: Location,
    base: Option<Location>,
    constant: Option<u64>,
}

#[derive(Default)]
pub struct Index {
    pub vars: Vec<Var>,
    pub types: BTreeMap<Id, Type>,
    /// 与 `vars` 对齐的 DIE 偏移，用于把延迟解析的 specification 变量放回
    /// 定义出现的原有顺序（Globals / Statics 列表按声明顺序展示）。
    orders: Vec<Id>,
    declarations: BTreeMap<Id, Declaration>,
    pending: Vec<PendingVar>,
}

impl Index {
    /// 回填带 `DW_AT_specification` / `DW_AT_abstract_origin` 的变量定义。
    /// 声明 DIE 可能位于另一个编译单元，故等全部 CU 索引完成后统一解析，
    /// 并按定义 DIE 的偏移插回原顺序。
    pub fn resolve_declarations(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        let mut resolved: Vec<(Id, Var)> = Vec::new();
        for p in pending {
            let Some(decl) = self.declarations.get(&p.origin) else {
                continue;
            };
            resolved.push((
                p.key,
                Var {
                    name: decl.name.clone(),
                    ty: if p.ty != 0 { p.ty } else { decl.ty },
                    global: p.global,
                    depth: p.depth,
                    scope: p.scope,
                    loc: p.loc,
                    base: p.base,
                    constant: p.constant,
                },
            ));
        }
        if !resolved.is_empty() {
            let old_vars = std::mem::take(&mut self.vars);
            let old_orders = std::mem::take(&mut self.orders);
            let mut all: Vec<(Id, Var)> = old_orders.into_iter().zip(old_vars).collect();
            all.extend(resolved);
            all.sort_by_key(|(key, _)| *key);
            self.orders = all.iter().map(|(key, _)| *key).collect();
            self.vars = all.into_iter().map(|(_, var)| var).collect();
        }
        self.declarations.clear();
    }
}
impl Index {
    pub fn ty(&self, mut id: Id) -> Option<&Type> {
        for _ in 0..20 {
            let t = self.types.get(&id)?;
            if !t.alias {
                return Some(t);
            }
            id = t.child
        }
        None
    }
    pub fn size(&self, mut id: Id) -> Option<usize> {
        let mut n = 1usize;
        for _ in 0..16 {
            let t = self.ty(id)?;
            if let Some(count) = t.array {
                n = n.checked_mul(count)?;
                id = t.child
            } else {
                return n.checked_mul(t.size);
            }
        }
        None
    }
}
fn location<'a>(
    d: &g::Dwarf<R<'a>>,
    u: &g::Unit<R<'a>>,
    attr: Option<A<R<'a>>>,
) -> Result<Location> {
    let mut ranges = vec![];
    if let Some(a) = attr {
        if let A::Exprloc(e) = a {
            ranges.push((0, u64::MAX, e.0.slice().to_vec()))
        } else if let Some(mut list) = d.attr_locations(u, a)? {
            while let Some(entry) = list.next()? {
                ensure!(ranges.len() < 4096, "location list limit");
                ranges.push((
                    entry.range.begin,
                    entry.range.end,
                    entry.data.0.slice().to_vec(),
                ))
            }
        }
    }
    Ok(Location {
        enc: u.encoding(),
        addr_base: u.addr_base.0,
        ranges,
    })
}
pub fn index<'a>(d: &g::Dwarf<R<'a>>, u: &g::Unit<R<'a>>, out: &mut Index) -> Result<()> {
    let id = |o: g::UnitOffset| o.to_debug_info_offset(&u.header).map_or(0, |v| v.0);
    let mut it = u.entries();
    let mut depth = 0isize;
    let mut parents: Vec<Id> = vec![];
    let mut scopes: Vec<(isize, Vec<g::Range>, Option<Location>)> = vec![];
    while let Some((delta, e)) = it.next_dfs()? {
        depth += delta;
        ensure!((0..256).contains(&depth), "invalid DIE depth");
        parents.truncate(depth as usize);
        let parent = parents.last().copied().unwrap_or_default();
        let key = id(e.offset());
        parents.push(key);
        while scopes.last().is_some_and(|s| s.0 >= depth) {
            scopes.pop();
        }
        let tag = e.tag();
        let name = || -> Result<String> {
            Ok(if let Some(a) = e.attr_value(g::DW_AT_name)? {
                d.attr_string(u, a)?.to_string_lossy().into_owned()
            } else {
                String::new()
            })
        };
        let ty = || -> Result<Id> {
            Ok(match e.attr_value(g::DW_AT_type)? {
                Some(A::UnitRef(r)) => id(r),
                Some(A::DebugInfoRef(r)) => r.0,
                _ => 0,
            })
        };
        let num = |k| -> Result<Option<u64>> { Ok(e.attr_value(k)?.and_then(|v| v.udata_value())) };
        match tag {
            g::DW_TAG_subprogram | g::DW_TAG_lexical_block | g::DW_TAG_inlined_subroutine => {
                let mut rs = d.die_ranges(u, e)?;
                let mut ranges = vec![];
                while let Some(r) = rs.next()? {
                    ranges.push(r)
                }
                let base = if tag == g::DW_TAG_subprogram {
                    Some(location(d, u, e.attr_value(g::DW_AT_frame_base)?)?)
                } else {
                    if ranges.is_empty() {
                        ranges = scopes.last().map(|s| s.1.clone()).unwrap_or_default()
                    }
                    scopes.last().and_then(|s| s.2.clone())
                };
                scopes.push((depth, ranges, base));
            }
            g::DW_TAG_variable | g::DW_TAG_formal_parameter => {
                let name = name()?;
                let declaration =
                    matches!(e.attr_value(g::DW_AT_declaration)?, Some(A::Flag(true)));
                let ty_id = ty()?;
                let reference = |k| -> Result<Option<Id>> {
                    Ok(match e.attr_value(k)? {
                        Some(A::UnitRef(r)) => Some(id(r)),
                        Some(A::DebugInfoRef(r)) => Some(r.0),
                        _ => None,
                    })
                };
                let origin =
                    reference(g::DW_AT_specification)?.or(reference(g::DW_AT_abstract_origin)?);
                if !name.is_empty() {
                    // 保存声明（以及 abstract 实例）的名字和类型，供引用它的
                    // 定义 DIE 和跨编译单元的 specification 回填使用。
                    out.declarations.insert(
                        key,
                        Declaration {
                            name: name.clone(),
                            ty: ty_id,
                        },
                    );
                }
                if declaration {
                    continue;
                }
                let global = scopes.is_empty();
                if global && tag == g::DW_TAG_formal_parameter {
                    continue;
                }
                let (scope, base) = scopes
                    .last()
                    .map(|s| (s.1.clone(), s.2.clone()))
                    .unwrap_or_default();
                let constant = e.attr_value(g::DW_AT_const_value)?.and_then(|v| {
                    v.udata_value()
                        .or_else(|| v.sdata_value().map(|i| i as u64))
                });
                let loc = location(d, u, e.attr_value(g::DW_AT_location)?)?;
                if name.is_empty() {
                    if let Some(origin) = origin {
                        out.pending.push(PendingVar {
                            key,
                            origin,
                            ty: ty_id,
                            global,
                            depth,
                            scope,
                            loc,
                            base,
                            constant,
                        });
                    }
                    continue;
                }
                let ty_id = if ty_id == 0 {
                    origin
                        .and_then(|o| out.declarations.get(&o).map(|d| d.ty))
                        .unwrap_or(0)
                } else {
                    ty_id
                };
                out.vars.push(Var {
                    name,
                    ty: ty_id,
                    global,
                    depth,
                    scope,
                    loc,
                    base,
                    constant,
                });
                out.orders.push(key);
            }
            g::DW_TAG_pointer_type
            | g::DW_TAG_base_type
            | g::DW_TAG_structure_type
            | g::DW_TAG_union_type
            | g::DW_TAG_enumeration_type
            | g::DW_TAG_array_type
            | g::DW_TAG_const_type
            | g::DW_TAG_volatile_type
            | g::DW_TAG_typedef
            | g::DW_TAG_restrict_type => {
                let pointer = tag == g::DW_TAG_pointer_type;
                let mut name = name()?;
                if name.is_empty() {
                    name = match tag {
                        g::DW_TAG_structure_type => "struct",
                        g::DW_TAG_union_type => "union",
                        g::DW_TAG_array_type => "array",
                        g::DW_TAG_pointer_type => "pointer",
                        _ => "value",
                    }
                    .into()
                }
                let encoding = e.attr_value(g::DW_AT_encoding)?;
                let child = ty()?;
                let alias = matches!(
                    tag,
                    g::DW_TAG_const_type
                        | g::DW_TAG_volatile_type
                        | g::DW_TAG_typedef
                        | g::DW_TAG_restrict_type
                );
                out.types.insert(
                    key,
                    Type {
                        name,
                        pointer,
                        child,
                        alias,
                        array: (tag == g::DW_TAG_array_type).then_some(0),
                        size: num(g::DW_AT_byte_size)?.unwrap_or(if pointer { 4 } else { 0 })
                            as usize,
                        signed: matches!(
                            encoding,
                            Some(A::Encoding(g::DW_ATE_signed | g::DW_ATE_signed_char))
                        ),
                        float: matches!(encoding, Some(A::Encoding(g::DW_ATE_float))),
                        ..Default::default()
                    },
                );
            }
            g::DW_TAG_subrange_type => {
                if let Some(t) = out.types.get_mut(&parent) {
                    let n = num(g::DW_AT_count)?
                        .or_else(|| {
                            num(g::DW_AT_upper_bound)
                                .ok()?
                                .and_then(|v| v.checked_add(1))
                        })
                        .unwrap_or_default() as usize;
                    if t.array == Some(0) {
                        t.array = Some(n)
                    } else if t.array.is_some() {
                        let old = t.child;
                        t.child = key;
                        out.types.insert(
                            key,
                            Type {
                                name: "array".into(),
                                child: old,
                                array: Some(n),
                                ..Default::default()
                            },
                        );
                    }
                }
            }
            g::DW_TAG_member => {
                let Some(t) = out.types.get_mut(&parent) else {
                    continue;
                };
                let name = name()?;
                if name.is_empty() {
                    continue;
                }
                let mut offset = match e.attr_value(g::DW_AT_data_member_location)? {
                    None => 0,
                    Some(A::Exprloc(expr)) => {
                        let mut ops = expr.operations(u.encoding());
                        let Some(g::Operation::PlusConstant { value }) = ops.next()? else {
                            continue;
                        };
                        if ops.next()?.is_some() {
                            continue;
                        }
                        u32::try_from(value)?
                    }
                    Some(v) => {
                        let Some(n) = v.udata_value() else { continue };
                        u32::try_from(n)?
                    }
                };
                let bits = if let Some(width) = num(g::DW_AT_bit_size)? {
                    let pos = if let Some(data) = num(g::DW_AT_data_bit_offset)? {
                        offset = (data / 8).try_into()?;
                        data % 8
                    } else {
                        let Some(bit) = num(g::DW_AT_bit_offset)? else {
                            continue;
                        };
                        let Some(pos) = num(g::DW_AT_byte_size)?
                            .and_then(|n| n.checked_mul(8))
                            .and_then(|n| n.checked_sub(bit))
                            .and_then(|n| n.checked_sub(width))
                        else {
                            continue;
                        };
                        pos
                    };
                    if width == 0 || width > 64 || pos > 64 - width {
                        continue;
                    }
                    Some((pos as u8, width as u8))
                } else {
                    None
                };
                t.members.push(Member {
                    name,
                    ty: ty()?,
                    offset,
                    bits,
                });
            }
            g::DW_TAG_enumerator => {
                if let Some(t) = out.types.get_mut(&parent)
                    && let Some(v) = e.attr_value(g::DW_AT_const_value)?.and_then(|v| {
                        v.sdata_value()
                            .or_else(|| v.udata_value().map(|n| n as i64))
                    })
                {
                    t.enums.insert(v, name()?);
                }
            }
            _ => (),
        }
        ensure!(
            out.vars.len() + out.types.len() < 300000,
            "excessive DWARF index"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gimli::write::{
        Address, AttributeValue as WV, Dwarf as WriteDwarf, EndianVec, Expression as WExpr,
        LineProgram, Reference as WRef, Sections, Unit as WriteUnit,
    };

    fn encoding() -> g::Encoding {
        g::Encoding {
            format: g::Format::Dwarf32,
            version: 4,
            address_size: 4,
        }
    }

    fn index_sections(sections: &Sections<EndianVec<g::LittleEndian>>) -> Result<Index> {
        let read = g::Dwarf::load(|id| -> Result<g::EndianSlice<'_, g::LittleEndian>> {
            Ok(g::EndianSlice::new(
                sections.get(id).map_or(&[][..], |w| w.slice()),
                g::LittleEndian,
            ))
        })?;
        let mut idx = Index::default();
        let mut headers = read.units();
        while let Some(header) = headers.next()? {
            let unit = read.unit(header)?;
            index(&read, &unit, &mut idx)?;
        }
        idx.resolve_declarations();
        Ok(idx)
    }

    #[test]
    fn specification_and_abstract_origin_restore_names_types_and_order() -> Result<()> {
        let enc = encoding();
        let mut dwarf = WriteDwarf::new();
        let decl_cu = dwarf.units.add(WriteUnit::new(enc, LineProgram::none()));
        let def_cu = dwarf.units.add(WriteUnit::new(enc, LineProgram::none()));
        let decl_root = dwarf.units.get(decl_cu).root();
        let def_root = dwarf.units.get(def_cu).root();

        let int_ty;
        let struct_ty;
        let decl_var;
        let param_decl;
        {
            let unit = dwarf.units.get_mut(decl_cu);
            int_ty = unit.add(decl_root, g::DW_TAG_base_type);
            {
                let die = unit.get_mut(int_ty);
                die.set(g::DW_AT_name, WV::String(b"int".to_vec()));
                die.set(g::DW_AT_byte_size, WV::Udata(4));
                die.set(g::DW_AT_encoding, WV::Encoding(g::DW_ATE_signed));
            }
            struct_ty = unit.add(decl_root, g::DW_TAG_structure_type);
            {
                let die = unit.get_mut(struct_ty);
                die.set(g::DW_AT_name, WV::String(b"lane_port".to_vec()));
                die.set(g::DW_AT_byte_size, WV::Udata(4));
            }
            let member = unit.add(struct_ty, g::DW_TAG_member);
            {
                let die = unit.get_mut(member);
                die.set(g::DW_AT_name, WV::String(b"valid".to_vec()));
                die.set(g::DW_AT_type, WV::UnitRef(int_ty));
                die.set(g::DW_AT_data_member_location, WV::Udata(0));
            }
            let first = unit.add(decl_root, g::DW_TAG_variable);
            {
                let die = unit.get_mut(first);
                die.set(g::DW_AT_name, WV::String(b"first_global".to_vec()));
                die.set(g::DW_AT_type, WV::UnitRef(int_ty));
                die.set(
                    g::DW_AT_location,
                    WV::Exprloc(WExpr::raw(vec![0x03, 0x00, 0x00, 0x00, 0x20])),
                );
            }
            decl_var = unit.add(decl_root, g::DW_TAG_variable);
            {
                let die = unit.get_mut(decl_var);
                die.set(g::DW_AT_name, WV::String(b"g_ports".to_vec()));
                die.set(g::DW_AT_type, WV::UnitRef(struct_ty));
                die.set(g::DW_AT_declaration, WV::Flag(true));
            }
            param_decl = unit.add(decl_root, g::DW_TAG_formal_parameter);
            {
                let die = unit.get_mut(param_decl);
                die.set(g::DW_AT_name, WV::String(b"arg".to_vec()));
                die.set(g::DW_AT_type, WV::UnitRef(int_ty));
                die.set(g::DW_AT_declaration, WV::Flag(true));
            }
        }

        {
            let unit = dwarf.units.get_mut(def_cu);
            let u32_ty = unit.add(def_root, g::DW_TAG_base_type);
            {
                let die = unit.get_mut(u32_ty);
                die.set(g::DW_AT_name, WV::String(b"u32".to_vec()));
                die.set(g::DW_AT_byte_size, WV::Udata(4));
                die.set(g::DW_AT_encoding, WV::Encoding(g::DW_ATE_unsigned));
            }
            // 定义 DIE：名字和类型都在 CU1 的声明 DIE 里。
            let def = unit.add(def_root, g::DW_TAG_variable);
            {
                let die = unit.get_mut(def);
                die.set(
                    g::DW_AT_specification,
                    WV::DebugInfoRef(WRef::Entry(decl_cu, decl_var)),
                );
                die.set(
                    g::DW_AT_location,
                    WV::Exprloc(WExpr::raw(vec![0x03, 0xf8, 0xaf, 0x05, 0x20])),
                );
            }
            let after = unit.add(def_root, g::DW_TAG_variable);
            {
                let die = unit.get_mut(after);
                die.set(g::DW_AT_name, WV::String(b"after_global".to_vec()));
                die.set(g::DW_AT_type, WV::UnitRef(u32_ty));
            }
            // 无名也无回指的 DIE 直接跳过。
            unit.add(def_root, g::DW_TAG_variable);
            // 回指非变量 DIE：找不到声明，解析时跳过。
            let orphan = unit.add(def_root, g::DW_TAG_variable);
            unit.get_mut(orphan).set(
                g::DW_AT_specification,
                WV::DebugInfoRef(WRef::Entry(decl_cu, decl_root)),
            );
            // 函数内的抽象参数实例：只有 abstract origin，没有 name/type。
            let sub = unit.add(def_root, g::DW_TAG_subprogram);
            {
                let die = unit.get_mut(sub);
                die.set(g::DW_AT_low_pc, WV::Address(Address::Constant(0x1000)));
                die.set(g::DW_AT_high_pc, WV::Udata(0x100));
            }
            let arg = unit.add(sub, g::DW_TAG_formal_parameter);
            unit.get_mut(arg).set(
                g::DW_AT_abstract_origin,
                WV::DebugInfoRef(WRef::Entry(decl_cu, param_decl)),
            );
        }

        let mut sections = Sections::new(EndianVec::new(g::LittleEndian));
        dwarf.write(&mut sections)?;
        let idx = index_sections(&sections)?;

        assert_eq!(
            idx.vars.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
            ["first_global", "g_ports", "after_global", "arg"]
        );
        assert_eq!(idx.orders.len(), idx.vars.len());
        assert!(
            idx.declarations.is_empty() && idx.pending.is_empty(),
            "回填后应清空临时索引"
        );

        let g_ports = idx.vars.iter().find(|v| v.name == "g_ports").unwrap();
        assert!(g_ports.global);
        let ty = idx.ty(g_ports.ty).expect("g_ports 的类型应从声明回填");
        assert_eq!(ty.name, "lane_port");
        assert_eq!(
            ty.members
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            ["valid"]
        );
        let after = idx.vars.iter().find(|v| v.name == "after_global").unwrap();
        assert_eq!(idx.ty(after.ty).unwrap().name, "u32");

        let arg = idx.vars.iter().find(|v| v.name == "arg").unwrap();
        assert!(!arg.global, "函数参数不是全局变量");
        assert!(!arg.scope.is_empty(), "参数保留所在函数的作用域");
        assert_eq!(idx.ty(arg.ty).unwrap().name, "int");
        Ok(())
    }

    #[test]
    fn resolve_declarations_ignores_unknown_origins_and_is_idempotent() -> Result<()> {
        let enc = encoding();
        let loc = || Location {
            enc,
            addr_base: 0,
            ranges: Vec::new(),
        };
        let mut idx = Index::default();
        // 只有定义 DIE、没有声明记入 declarations。
        idx.pending.push(PendingVar {
            key: 7,
            origin: 99,
            ty: 0,
            global: true,
            depth: 0,
            scope: Vec::new(),
            loc: loc(),
            base: None,
            constant: None,
        });
        idx.resolve_declarations();
        assert!(idx.vars.is_empty(), "找不到声明时不应生成无名变量");
        assert!(idx.pending.is_empty() && idx.declarations.is_empty());

        // 正常回填后再次调用不应重复追加，orders 与 vars 保持对齐。
        // 定义没有类型时继承声明类型；定义自带类型时优先于声明。
        idx.declarations.insert(
            5,
            Declaration {
                name: String::from("late"),
                ty: 11,
            },
        );
        idx.declarations.insert(
            6,
            Declaration {
                name: String::from("typed"),
                ty: 12,
            },
        );
        for (key, origin, ty) in [(8, 5, 0), (9, 6, 22)] {
            idx.pending.push(PendingVar {
                key,
                origin,
                ty,
                global: true,
                depth: 0,
                scope: Vec::new(),
                loc: loc(),
                base: None,
                constant: None,
            });
        }
        idx.resolve_declarations();
        idx.resolve_declarations();
        assert_eq!(idx.vars.len(), 2);
        assert_eq!(idx.vars[0].name, "late");
        assert_eq!(idx.vars[0].ty, 11);
        assert_eq!(idx.vars[1].name, "typed");
        assert_eq!(idx.vars[1].ty, 22);
        assert_eq!(idx.orders, vec![8, 9]);
        assert!(idx.declarations.is_empty() && idx.pending.is_empty());
        Ok(())
    }
}
