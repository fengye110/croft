//! Non-mutating expression subset. Parsing completes before target access.
use super::{values::Item, *};
#[derive(Debug)]
enum Ast {
    Id(String),
    Num(u64),
    Unary(String, Box<Ast>),
    Binary(String, Box<Ast>, Box<Ast>),
    Field(Box<Ast>, String),
}
struct Parser<'a> {
    tokens: Vec<&'a str>,
    i: usize,
}
fn prec(op: &str) -> u8 {
    match op {
        "||" => 1,
        "&&" => 2,
        "|" => 3,
        "^" => 4,
        "&" => 5,
        "==" | "!=" => 6,
        "<" | ">" | "<=" | ">=" => 7,
        "<<" | ">>" => 8,
        "+" | "-" => 9,
        "*" | "/" | "%" => 10,
        _ => 0,
    }
}
fn parse(mut s: &str) -> Result<Ast> {
    ensure!(
        s.len() <= 2048 && s.is_ascii(),
        "expression length or encoding"
    );
    let mut tokens = vec![];
    while !s.is_empty() {
        s = s.trim_start();
        if s.is_empty() {
            break;
        }
        ensure!(tokens.len() < 128, "expression token limit");
        let n = s
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
            .count();
        let n = if n > 0 {
            n
        } else if [
            "->", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "++", "--",
        ]
        .iter()
        .any(|k| s.starts_with(k))
        {
            2
        } else {
            1
        };
        tokens.push(&s[..n]);
        s = &s[n..]
    }
    let mut p = Parser { tokens, i: 0 };
    let tree = p.expression(1, 0)?;
    ensure!(p.peek() == "", "unexpected token {}", p.peek());
    Ok(tree)
}
impl<'a> Parser<'a> {
    fn peek(&self) -> &'a str {
        self.tokens.get(self.i).copied().unwrap_or("")
    }
    fn next(&mut self) -> Result<&'a str> {
        let t = self.peek();
        ensure!(!t.is_empty(), "missing operand");
        self.i += 1;
        Ok(t)
    }
    fn expression(&mut self, min: u8, d: usize) -> Result<Ast> {
        ensure!(d < 32, "expression too deep");
        let s = self.next()?;
        let mut a = match s {
            "(" => {
                let x = self.expression(1, d + 1)?;
                ensure!(self.next()? == ")", "missing )");
                x
            }
            "*" | "&" | "!" | "~" | "+" | "-" => {
                Ast::Unary(s.into(), Box::new(self.expression(11, d + 1)?))
            }
            t if t.as_bytes()[0].is_ascii_digit() => {
                let v = t.trim_end_matches(['u', 'U', 'l', 'L']);
                Ast::Num(
                    if let Some(x) = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
                        u64::from_str_radix(x, 16)?
                    } else {
                        v.parse()?
                    },
                )
            }
            t if t.starts_with(['_', '$']) || t.as_bytes()[0].is_ascii_alphabetic() => {
                Ast::Id(t.into())
            }
            _ => bail!("unsupported operand"),
        };
        loop {
            let op = self.peek();
            if op == "." || op == "->" {
                self.next()?;
                if op == "->" {
                    a = Ast::Unary("*".into(), Box::new(a))
                }
                a = Ast::Field(Box::new(a), self.next()?.into());
                continue;
            }
            if op == "[" {
                self.next()?;
                let sub = self.expression(1, d + 1)?;
                ensure!(self.next()? == "]", "missing ]");
                a = Ast::Binary("[]".into(), Box::new(a), Box::new(sub));
                continue;
            }
            let n = prec(op);
            if n < min {
                break;
            }
            self.i += 1;
            a = Ast::Binary(
                op.into(),
                Box::new(a),
                Box::new(self.expression(n + 1, d + 1)?),
            )
        }
        Ok(a)
    }
}
fn binary(op: &str, x: u64, y: u64, signed: bool) -> Result<u64> {
    let (a, b) = (x as i64, y as i64);
    let less = if signed { a < b } else { x < y };
    let eq = x == y;
    Ok(match op {
        "&&" | "||" => (y != 0) as u64,
        "==" => eq as u64,
        "!=" => (!eq) as u64,
        "<" => less as u64,
        "<=" => (less || eq) as u64,
        ">" => (!less && !eq) as u64,
        ">=" => (!less) as u64,
        "&" => x & y,
        "|" => x | y,
        "^" => x ^ y,
        "<<" | ">>" => {
            ensure!(y < 32, "shift outside M3 word");
            if op == "<<" {
                (x << y) & 0xffff_ffff
            } else if signed {
                (a >> y) as u64
            } else {
                x >> y
            }
        }
        "+" | "-" | "*" | "/" | "%" => {
            let z = match op {
                "+" => a.checked_add(b),
                "-" => a.checked_sub(b),
                "*" => a.checked_mul(b),
                "/" => a.checked_div(b),
                _ => a.checked_rem(b),
            }
            .context("arithmetic overflow or zero divisor")?;
            if signed {
                ensure!(i32::try_from(z).is_ok(), "signed overflow");
                z as u64
            } else {
                z as u32 as u64
            }
        }
        _ => bail!("unsupported operator"),
    })
}
impl Session {
    pub(super) fn expression(&mut self, s: &str, frame: usize) -> Result<Item> {
        self.eval(&parse(s)?, frame)
    }
    fn eval(&mut self, ast: &Ast, frame: usize) -> Result<Item> {
        match ast {
            Ast::Id(s) => self.lookup(s, frame),
            Ast::Num(n) => Ok(Item::int(*n)),
            Ast::Field(x, n) => {
                let obj = self.eval(x, frame)?;
                self.member(&obj, n)
            }
            Ast::Unary(op, t) => {
                let i = self.eval(t, frame)?;
                match op.as_str() {
                    "*" => self.element(&i, 0),
                    "&" => {
                        ensure!(i.bits.is_none(), "bit field has no address");
                        Ok(Item {
                            pointer_to: Some(i.ty),
                            ..Item::int(i.addr.context("not addressable")? as u64)
                        })
                    }
                    _ => {
                        let x = self.numeric(&i)?;
                        Ok(Item::int(match op.as_str() {
                            "!" => (x == 0) as u64,
                            "~" => (!x) & 0xffff_ffff,
                            "-" => (x as i64).checked_neg().context("overflow")? as u64,
                            _ => x,
                        }))
                    }
                }
            }
            Ast::Binary(op, left, right) => {
                let l = self.eval(left, frame)?;
                if op == "[]" {
                    let r = self.eval(right, frame)?;
                    let idx = self.numeric(&r)?;
                    return self.element(&l, idx as i64);
                }
                let x = self.numeric(&l)?;
                if op == "&&" && x == 0 {
                    return Ok(Item::int(0));
                }
                if op == "||" && x != 0 {
                    return Ok(Item::int(1));
                }
                let r = self.eval(right, frame)?;
                let y = self.numeric(&r)?;
                if matches!(op.as_str(), "+" | "-")
                    && (l.pointer_to.is_some()
                        || self.img.locals.ty(l.ty).is_some_and(|t| t.pointer))
                {
                    let off = i64::try_from(y)?;
                    let i = self.element(&l, if op == "-" { -off } else { off })?;
                    return Ok(Item {
                        pointer_to: Some(i.ty),
                        ..Item::int(i.addr.context("no address")? as u64)
                    });
                }
                let signed = [&l, &r].iter().any(|i| {
                    self.img.locals.ty(i.ty).is_some_and(|t| t.signed)
                        || i.raw.is_some_and(|v| v > i64::MAX as u64)
                });
                Ok(Item::int(binary(op, x, y, signed)?))
            }
        }
    }
}
#[test]
fn grammar() {
    for s in [
        "p && p->data[1].v != 2",
        "*(&x)",
        "rx[3].a & 0xff",
        "(1<<3)+4",
    ] {
        parse(s).unwrap();
    }
    for s in ["a++", "f()", "x=4", "p->", "x[1"] {
        assert!(parse(s).is_err())
    }
    assert!(binary("/", 2, 0, false).is_err());
    assert!(binary("<<", 1, 32, false).is_err())
}

pub(super) fn validate(s: &str) -> Result<()> {
    parse(s).map(|_| ())
}
