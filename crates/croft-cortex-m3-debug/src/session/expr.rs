//! Non-mutating expression subset. Parsing completes before target access.
use super::{values::Item, *};
#[derive(Debug)]
enum Ast {
    Id(String),
    Num(u64),
    Unary(String, Box<Ast>),
    Binary(String, Box<Ast>, Box<Ast>),
    Field(Box<Ast>, String),
    Cast(String, Box<Ast>),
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
        if s.starts_with('\'') {
            let bytes = s.as_bytes();
            let mut n = 1;
            while n < bytes.len() {
                match bytes[n] {
                    b'\\' => n += 2,
                    b'\'' => {
                        n += 1;
                        break;
                    }
                    _ => n += 1,
                }
            }
            ensure!(
                n >= 3 && n <= 12 && bytes.get(n - 1) == Some(&b'\''),
                "bad character literal"
            );
            tokens.push(&s[..n]);
            s = &s[n..];
            continue;
        }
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
fn ident(t: &str) -> bool {
    let b = t.as_bytes();
    !b.is_empty()
        && (b[0].is_ascii_alphabetic() || b[0] == b'_')
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
}
fn known_type_word(t: &str) -> bool {
    matches!(
        t,
        "uint8_t"
            | "uint16_t"
            | "uint32_t"
            | "uint64_t"
            | "int8_t"
            | "int16_t"
            | "int32_t"
            | "int64_t"
            | "size_t"
            | "ssize_t"
            | "uintptr_t"
            | "intptr_t"
            | "ptrdiff_t"
            | "wchar_t"
            | "char16_t"
            | "char32_t"
    ) || t.ends_with("_t")
}
fn char_literal(t: &str) -> Result<u64> {
    let b = t.as_bytes();
    ensure!(
        b.len() >= 3 && b[0] == b'\'' && b[b.len() - 1] == b'\'',
        "bad character literal"
    );
    let body = &t[1..t.len() - 1];
    let mut it = body.chars();
    let first = it.next().context("empty character literal")?;
    let v = if first == '\\' {
        match it.next().context("bad character escape")? {
            'n' => u64::from(b'\n'),
            't' => u64::from(b'\t'),
            'r' => u64::from(b'\r'),
            '0' => 0,
            '\\' => u64::from(b'\\'),
            '\'' => u64::from(b'\''),
            '"' => u64::from(b'"'),
            'x' => {
                let mut hex = String::new();
                for _ in 0..2 {
                    hex.push(it.next().context("short hex escape")?);
                }
                u64::from_str_radix(&hex, 16)?
            }
            other => other as u64,
        }
    } else {
        first as u64
    };
    ensure!(it.next().is_none(), "multi-character literal unsupported");
    Ok(v)
}
impl<'a> Parser<'a> {
    /// 尝试把 `(` 后的 token 解析成 C 风格类型转换；不是转换时恢复解析位置。
    fn try_cast(&mut self, d: usize) -> Result<Option<Ast>> {
        let save = self.i;
        let mut words: Vec<&'a str> = vec![];
        let mut stars = 0usize;
        let known;
        while matches!(self.peek(), "const" | "volatile") {
            self.next()?;
        }
        if matches!(self.peek(), "struct" | "union" | "enum") {
            words.push(self.next()?);
            let name = self.next()?;
            ensure!(ident(name), "bad type name");
            words.push(name);
            known = true;
        } else if matches!(
            self.peek(),
            "unsigned"
                | "signed"
                | "short"
                | "long"
                | "int"
                | "char"
                | "float"
                | "double"
                | "void"
                | "bool"
                | "_Bool"
        ) {
            while matches!(
                self.peek(),
                "unsigned"
                    | "signed"
                    | "short"
                    | "long"
                    | "int"
                    | "char"
                    | "float"
                    | "double"
                    | "void"
                    | "bool"
                    | "_Bool"
            ) {
                words.push(self.next()?);
            }
            known = true;
        } else if ident(self.peek()) {
            let word = self.next()?;
            words.push(word);
            known = known_type_word(word);
        } else {
            self.i = save;
            return Ok(None);
        }
        while self.peek() == "*" {
            self.next()?;
            stars += 1;
            ensure!(stars < 16, "too many pointer levels");
        }
        if self.peek() != ")" {
            self.i = save;
            return Ok(None);
        }
        let after = self.tokens.get(self.i + 1).copied().unwrap_or("");
        let operand = !after.is_empty()
            && (ident(after)
                || after == "("
                || after == "*"
                || after == "&"
                || after == "!"
                || after == "~"
                || after == "+"
                || after == "-"
                || after.starts_with('\'')
                || after.as_bytes()[0].is_ascii_digit());
        let strict = !after.is_empty()
            && (ident(after)
                || after == "("
                || after.starts_with('\'')
                || after.as_bytes()[0].is_ascii_digit());
        if !operand || !(known || stars > 0 || strict) {
            self.i = save;
            return Ok(None);
        }
        self.next()?;
        let inner = self.expression(11, d + 1)?;
        let mut name = words.join(" ");
        for _ in 0..stars {
            if !name.is_empty() {
                name.push(' ');
            }
            name.push('*');
        }
        Ok(Some(Ast::Cast(name, Box::new(inner))))
    }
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
                if let Some(cast) = self.try_cast(d)? {
                    cast
                } else {
                    let x = self.expression(1, d + 1)?;
                    ensure!(self.next()? == ")", "missing )");
                    x
                }
            }
            "*" | "&" | "!" | "~" | "+" | "-" => {
                Ast::Unary(s.into(), Box::new(self.expression(11, d + 1)?))
            }
            t if t.as_bytes()[0].is_ascii_digit() => {
                let v = t.trim_end_matches(['u', 'U', 'l', 'L']);
                Ast::Num(
                    if let Some(x) = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
                        u64::from_str_radix(x, 16)?
                    } else if let Some(x) = v.strip_prefix("0b").or_else(|| v.strip_prefix("0B")) {
                        u64::from_str_radix(x, 2)?
                    } else {
                        v.parse()?
                    },
                )
            }
            t if t.starts_with('\'') => Ast::Num(char_literal(t)?),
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
            Ast::Cast(ty, x) => {
                let item = self.eval(x, frame)?;
                self.cast(ty, item)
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

#[test]
fn casts_and_literals_parse() {
    // C 风格类型转换（基础类型、多词类型、结构体/联合/枚举标签与指针）。
    assert!(matches!(
        parse("(int)x").unwrap(),
        Ast::Cast(ty, _) if ty == "int"
    ));
    assert!(matches!(
        parse("*(int *)0x08000000").unwrap(),
        Ast::Unary(op, inner)
            if op == "*" && matches!(*inner, Ast::Cast(ref ty, _) if ty == "int *")
    ));
    assert!(matches!(
        parse("(unsigned long long)x").unwrap(),
        Ast::Cast(ty, _) if ty == "unsigned long long"
    ));
    assert!(matches!(
        parse("(struct foo *)p").unwrap(),
        Ast::Cast(ty, _) if ty == "struct foo *"
    ));
    assert!(matches!(
        parse("(const unsigned char *)p").unwrap(),
        Ast::Cast(ty, _) if ty == "unsigned char *"
    ));
    // 普通括号表达式不能被误判为类型转换。
    assert!(matches!(parse("(x) + 1").unwrap(), Ast::Binary(op, ..) if op == "+"));
    assert!(matches!(parse("(x)").unwrap(), Ast::Id(s) if s == "x"));
    // 字符字面量、转义、0b 二进制与 0x 十六进制字面量。
    assert!(matches!(parse("'A'").unwrap(), Ast::Num(65)));
    assert!(matches!(parse("'\\n'").unwrap(), Ast::Num(10)));
    assert!(matches!(parse("'\\x41'").unwrap(), Ast::Num(65)));
    assert!(matches!(parse("0b1010").unwrap(), Ast::Num(10)));
    assert!(matches!(parse("0x10").unwrap(), Ast::Num(16)));
    assert!(matches!(parse("0b1010 + '\\0'").unwrap(), Ast::Binary(op, ..) if op == "+"));
    // 没有操作数时 `(int)` 保留为普通括号变量表达式（在求值阶段才会
    // 报 unknown identifier），不能被误当作转换语法吞掉后续 token。
    assert!(matches!(parse("(int)").unwrap(), Ast::Id(s) if s == "int"));
    // 多字符字面量、非法转义、非法二进制与不完整标签转换仍拒绝。
    for bad in ["'AB'", "'\\x4'", "0b102", "(struct foo *)"] {
        assert!(parse(bad).is_err(), "{bad}");
    }
    assert_eq!(char_literal("'\\n'").unwrap(), 10);
    assert_eq!(char_literal("'\\t'").unwrap(), 9);
    assert_eq!(char_literal("'\\0'").unwrap(), 0);
    assert_eq!(char_literal("'\\\\'").unwrap(), 92);
    assert_eq!(char_literal("'\\''").unwrap(), 39);
    assert!(char_literal("''").is_err());
    assert!(char_literal("'ab'").is_err());
}

pub(super) fn validate(s: &str) -> Result<()> {
    parse(s).map(|_| ())
}
