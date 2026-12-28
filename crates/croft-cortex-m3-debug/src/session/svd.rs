//! Inspect CMSIS-SVD metadata and decode explicitly supplied samples offline.
//! Generic RSP memory reads do not guarantee a single 32-bit peripheral access.
use super::*;
use roxmltree::Node;
use std::fmt::Write;
fn text<'a>(n: Node<'a, '_>, key: &str) -> Option<&'a str> {
    n.children()
        .find(|c| c.has_tag_name(key))?
        .text()
        .map(str::trim)
}
pub(super) fn inspect(xml: &str, path: Option<&str>, sample: Option<u32>) -> Result<String> {
    ensure!(!xml.is_empty(), "set svdFile in launch.json");
    let doc = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            nodes_limit: 300000,
            ..Default::default()
        },
    )?;
    let mut out = String::new();
    for block in doc.descendants().filter(|n| n.has_tag_name("peripheral")) {
        let Some(name) = text(block, "name") else {
            continue;
        };
        let Some((p, k)) = path.map(|s| s.split_once('.').unwrap_or((s, ""))) else {
            writeln!(out, "{name}  {}", text(block, "baseAddress").unwrap_or("?"))?;
            continue;
        };
        if p != name {
            continue;
        }
        let base = number(text(block, "baseAddress").context("baseAddress")?)?;
        for reg in block
            .children()
            .filter(|n| n.has_tag_name("registers"))
            .flat_map(|r| r.children())
            .filter(|n| n.has_tag_name("register"))
        {
            let Some(id) = text(reg, "name") else {
                continue;
            };
            if !k.is_empty() && id != k {
                continue;
            }
            let addr = base
                .checked_add(number(text(reg, "addressOffset").context("offset")?)?)
                .context("overflow")?;
            let side = reg.descendants().any(|v| v.has_tag_name("readAction"));
            writeln!(
                out,
                "{addr:#010X} {p}.{id} {} {}",
                text(reg, "access").unwrap_or(""),
                if side { "read side effects" } else { "" }
            )?;
            if k.is_empty() {
                continue;
            }
            for f in reg.descendants().filter(|n| n.has_tag_name("field")) {
                let (lo, hi) = if let Some(s) = text(f, "bitRange") {
                    let (h, l) = s
                        .trim_matches(['[', ']'])
                        .split_once(':')
                        .context("bitRange")?;
                    (number(l)?, number(h)?)
                } else if let Some(l) = text(f, "bitOffset") {
                    let l = number(l)?;
                    let w = number(text(f, "bitWidth").unwrap_or("1"))?;
                    ensure!((1..=32).contains(&w) && l < 32, "width");
                    (l, l + w - 1)
                } else {
                    (
                        number(text(f, "lsb").context("lsb")?)?,
                        number(text(f, "msb").context("msb")?)?,
                    )
                };
                ensure!(lo <= hi && hi < 32, "invalid field");
                let value = sample
                    .map(|v| format!(" = {:#x}", (v >> lo) & (u32::MAX >> (31 - hi + lo))))
                    .unwrap_or_default();
                writeln!(
                    out,
                    "  [{hi}:{lo}] {}{value}",
                    text(f, "name").unwrap_or("?")
                )?;
            }
        }
    }
    ensure!(
        !out.is_empty() && out.len() < 1 << 20,
        "no matching peripheral/register or oversized report"
    );
    Ok(out)
}
#[test]
fn decode() {
    let xml = "<device><peripheral><name>P</name><baseAddress>0x4000</baseAddress><registers><register><name>X</name><addressOffset>4</addressOffset><field><name>F</name><bitRange>[5:3]</bitRange></field></register></registers></peripheral></device>";
    let r = inspect(xml, Some("P.X"), Some(24)).unwrap();
    assert!(r.contains("F = 0x3"))
}
