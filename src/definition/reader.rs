//! Reads `.ling` files into a [`Def`].
use crate::definition::ast::*;
use crate::diag::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Words that cannot name a variable or a label.
pub const RESERVED: &[&str] = &["and", "as", "at", "attempt", "break", "continue", "else", "fail", "false", "fn", "for", "if", "in", "is", "let", "match", "none", "not", "or", "return", "some", "true", "var", "warn", "when", "while", "without"];

#[derive(Clone, Debug, PartialEq)]
enum T { Id(S), Num(i128), Flt(f64), Str, Quote, Sym(&'static str), Eof }

#[derive(Clone, Debug)]
struct Tok { t: T, start: usize, end: usize, nl: bool, col: usize }

const SYMS: &[&str] = &["<=>", "..=", "...", "=>", "->", "<->", "==", "!=", "<=", ">=", "??", "?.", "..", "{", "}", "(", ")", "[", "]", "<", ">", ",", ";", ":", ".", "=", "+", "-", "*", "/", "%", "?", "!", "&", "|", "~", "$", "@", "^", "#", "\\", "…"];

struct Reader<'a> {
    src: &'a str,
    file: u32,
    pos: usize,
    peeked: Option<Tok>,
    def: &'a mut Def,
    dir: PathBuf,
    no_lambda: bool,
    quotes: &'a mut usize,
    notes: &'a mut Vec<Diag>,
    load: &'a dyn Fn(&Path) -> Option<String>,
}

type P<X> = Res<X>;

/// Reads a language definition and everything it uses.
pub fn read(path: &Path, load: &dyn Fn(&Path) -> Option<String>, notes: &mut Vec<Diag>) -> P<Def> {
    let mut def = Def::default();
    let mut quotes = 0;
    read_file(path, &mut def, &mut quotes, notes, load, Span::default())?;
    if def.name.is_empty() {
        let id = def.span;
        return Err(Box::new(Diag::error("this file does not start with `language Name`", id).help("add a first line such as `language Tiny`")));
    }
    Ok(def)
}

fn read_file(path: &Path, def: &mut Def, quotes: &mut usize, notes: &mut Vec<Diag>, load: &dyn Fn(&Path) -> Option<String>, from: Span) -> P<()> {
    let shown = path.to_string_lossy().into_owned();
    if def.files.iter().any(|f| f.0 == shown) { return Ok(()) }
    let Some(text) = load(path) else { return err(format!("cannot read `{shown}`"), from) };
    let text = text.replace("\r\n", "\n");
    let file = add_file(&shown, &text);
    if def.files.is_empty() { def.span = Span::new(file, 0, 0) }
    def.files.push((shown, text.clone()));
    let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let mut r = Reader { src: &text, file, pos: 0, peeked: None, def, dir, no_lambda: false, quotes, notes, load };
    while r.peek().t != T::Eof { r.item()? }
    Ok(())
}

fn dedent(s: &str) -> String {
    let body = s.strip_prefix('\n').unwrap_or(s);
    let ind = body.lines().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let mut out: Vec<&str> = body.split('\n').map(|l| l.get(ind..).unwrap_or("")).collect();
    if out.last().is_some_and(|l| l.trim().is_empty()) { out.pop(); }
    out.join("\n")
}

impl<'a> Reader<'a> {
    // ----- words -----

    fn lex(&self) -> Tok {
        let b = self.src.as_bytes();
        let mut p = self.pos;
        let mut nl = p == 0;
        loop {
            match b.get(p) {
                Some(b'\n') => { nl = true; p += 1 }
                Some(c) if c.is_ascii_whitespace() => p += 1,
                Some(b'/') if b.get(p + 1) == Some(&b'/') => while p < b.len() && b[p] != b'\n' { p += 1 },
                Some(b'/') if b.get(p + 1) == Some(&b'*') => {
                    let e = self.src[p..].find("*/").map_or(b.len(), |i| p + i + 2);
                    nl |= self.src[p..e].contains('\n');
                    p = e
                }
                _ => break,
            }
        }
        let col = p - self.src[..p].rfind('\n').map_or(0, |i| i + 1);
        let tok = |t, end| Tok { t, start: p, end, nl, col };
        let Some(c) = self.src[p..].chars().next() else { return tok(T::Eof, p) };
        if c == '"' { return tok(T::Str, p + 1) }
        if c == '`' { return tok(T::Quote, p + 1) }
        if c.is_ascii_digit() {
            let mut e = p;
            while e < b.len() && (b[e].is_ascii_alphanumeric() || b[e] == b'_') { e += 1 }
            if b.get(e) == Some(&b'.') && b.get(e + 1).is_some_and(|c| c.is_ascii_digit()) {
                e += 1;
                while e < b.len() && (b[e].is_ascii_digit() || b[e] == b'_') { e += 1 }
                return tok(T::Flt(self.src[p..e].replace('_', "").parse().unwrap_or(0.0)), e);
            }
            let s = self.src[p..e].replace('_', "");
            let n = if let Some(h) = s.strip_prefix("0x") { i128::from_str_radix(h, 16) } else if let Some(h) = s.strip_prefix("0b") { i128::from_str_radix(h, 2) } else { s.parse() };
            return tok(n.map_or(T::Sym("?!"), T::Num), e);
        }
        if c.is_alphabetic() || c == '_' {
            let e = self.src[p..].char_indices().find(|(_, c)| !(c.is_alphanumeric() || *c == '_')).map_or(self.src.len(), |(i, _)| p + i);
            return tok(T::Id(self.src[p..e].into()), e);
        }
        for s in SYMS { if self.src[p..].starts_with(s) { return tok(T::Sym(s), p + s.len()) } }
        tok(T::Sym("?!"), p + c.len_utf8())
    }
    fn peek(&mut self) -> Tok {
        if self.peeked.is_none() { self.peeked = Some(self.lex()) }
        self.peeked.clone().unwrap()
    }
    fn next(&mut self) -> Tok { let t = self.peek(); self.pos = t.end; self.peeked = None; t }
    fn go(&mut self, pos: usize) { self.pos = pos; self.peeked = None }
    fn peek2(&mut self) -> Tok { let t = self.peek(); let old = self.pos; self.pos = t.end; let n = self.lex(); self.pos = old; n }
    fn span(&self, a: usize) -> Span { Span::new(self.file, a, self.pos) }
    fn sp(&self, t: &Tok) -> Span { Span::new(self.file, t.start, t.end) }
    fn is(&mut self, s: &str) -> bool { matches!(self.peek().t, T::Sym(x) if x == s) }
    fn is_id(&mut self, s: &str) -> bool { matches!(self.peek().t, T::Id(x) if &*x == s) }
    fn eat(&mut self, s: &str) -> bool { let y = self.is(s); if y { self.next(); } y }
    fn eat_id(&mut self, s: &str) -> bool { let y = self.is_id(s); if y { self.next(); } y }
    fn found(&mut self) -> String {
        let t = self.peek();
        match t.t { T::Eof => "the end of the file".into(), T::Str => "a text".into(), T::Quote => "a quote".into(), _ => format!("`{}`", &self.src[t.start..t.end]) }
    }
    fn expect(&mut self, s: &str) -> P<Tok> {
        if self.is(s) { return Ok(self.next()) }
        self.wrong(&format!("`{s}`"))
    }
    fn wrong<X>(&mut self, what: &str) -> P<X> {
        let (t, f) = (self.peek(), self.found());
        Err(Box::new(Diag::error(format!("expected {what}, but found {f}"), self.sp(&t))))
    }
    fn ident(&mut self, what: &str) -> P<S> {
        match self.peek().t { T::Id(s) => { self.next(); Ok(s) } _ => self.wrong(what) }
    }
    fn small(&mut self, what: &str) -> P<S> {
        let t = self.peek();
        let s = self.ident(what)?;
        if RESERVED.contains(&&*s) { return Err(Box::new(Diag::error(format!("`{s}` is a reserved word and cannot be a name"), self.sp(&t)).help(format!("choose another name, for example `{s}_part`")))) }
        Ok(s)
    }
    fn upper(&mut self, what: &str) -> P<S> {
        let t = self.peek();
        let s = self.ident(what)?;
        if !s.starts_with(char::is_uppercase) { return Err(Box::new(Diag::error(format!("{what} must start with a capital letter"), self.sp(&t)))) }
        Ok(s)
    }
    fn path(&mut self) -> P<S> {
        let mut s = self.ident("a name")?.to_string();
        while self.is(".") && matches!(self.peek2().t, T::Id(_)) { self.next(); s = s + "." + &self.ident("a name")? }
        Ok(s.into())
    }

    // ----- text -----

    fn escape(&mut self, out: &mut String) -> P<()> {
        let c = self.src[self.pos + 1..].chars().next().unwrap_or('\\');
        self.pos += 1 + c.len_utf8();
        out.push(match c { 'n' => '\n', 't' => '\t', 'r' => '\r', '0' => '\0', c => c });
        Ok(())
    }
    /// A text without values in it, as used in patterns.
    fn plain(&mut self) -> P<S> {
        let t = self.next();
        if t.t != T::Str { self.go(t.start); return self.wrong("a text in quotes") }
        if self.src[t.start..].starts_with("\"\"\"") {
            let from = t.start + 3;
            let Some(e) = self.src[from..].find("\"\"\"") else { return err("this text is never closed", self.sp(&t)) };
            self.go(from + e + 3);
            return Ok(dedent(&self.src[from..from + e]).into());
        }
        let mut s = String::new();
        loop {
            match self.src[self.pos..].chars().next() {
                Some('"') => { self.go(self.pos + 1); return Ok(s.into()) }
                Some('\\') => self.escape(&mut s)?,
                Some('\n') | None => return err("this text is never closed", self.sp(&t)),
                Some(c) => { s.push(c); self.pos += c.len_utf8() }
            }
        }
    }
    /// A text in helper code, where `{…}` inserts a value.
    fn text(&mut self) -> P<Ex> {
        let t = self.peek();
        if self.src[t.start..].starts_with("\"\"\"") {
            let s = self.plain()?;
            return Ok(self.ex(ExK::Str(vec![Piece::Text(s)]), t.start));
        }
        self.next();
        let (mut out, mut s) = (vec![], String::new());
        loop {
            match self.src[self.pos..].chars().next() {
                Some('"') => {
                    self.go(self.pos + 1);
                    if !s.is_empty() || out.is_empty() { out.push(Piece::Text(s.into())) }
                    return Ok(self.ex(ExK::Str(out), t.start));
                }
                Some('\\') => self.escape(&mut s)?,
                Some('{') => {
                    if !s.is_empty() { out.push(Piece::Text(std::mem::take(&mut s).into())) }
                    self.go(self.pos + 1);
                    let old = std::mem::replace(&mut self.no_lambda, false);
                    out.push(Piece::Code(self.expr()?));
                    self.no_lambda = old;
                    if !self.is("}") { return self.wrong("`}` after the value; write `\\{` for a plain brace") }
                    let e = self.peek().end;
                    self.go(e);
                }
                Some('\n') | None => return err("this text is never closed", self.sp(&t)),
                Some(c) => { s.push(c); self.pos += c.len_utf8() }
            }
        }
    }
    fn quote(&mut self, rule: Option<S>, start: usize) -> P<Quote> {
        let t = self.peek();
        let fence = if self.src[t.start..].starts_with("``") { "``" } else { "`" };
        let from = t.start + fence.len();
        let Some(e) = self.src[from..].find(fence) else { return err("this quote is never closed", self.sp(&t)) };
        self.go(from + e + fence.len());
        *self.quotes += 1;
        let _ = start;
        Ok(Quote { rule, text: self.src[from..from + e].into(), span: Span::new(self.file, from, from + e), id: *self.quotes })
    }

    // ----- helper code -----

    fn ex(&self, k: ExK, start: usize) -> Ex { Ex { k: Rc::new(k), span: self.span(start) } }

    fn expr(&mut self) -> P<Ex> {
        let t = self.peek();
        if !self.no_lambda {
            if let T::Id(n) = &t.t && !RESERVED.contains(&&**n) && self.peek2().t == T::Sym("=>") {
                self.next(); self.next();
                let b = self.expr()?;
                let p = if &**n == "_" { HPat::Any } else { HPat::Bind(n.clone()) };
                return Ok(self.ex(ExK::Lambda(vec![p], b), t.start));
            }
            if t.t == T::Sym("(") {
                let old = self.pos;
                self.next();
                let mut ps = vec![];
                let ok = loop {
                    if self.eat(")") { break self.is("=>") }
                    match self.hpat() { Ok(p) => ps.push(p), Err(_) => break false }
                    if !self.eat(",") && !self.is(")") { break false }
                };
                if ok {
                    self.next();
                    let b = self.expr()?;
                    return Ok(self.ex(ExK::Lambda(ps, b), t.start));
                }
                self.go(old);
            }
        }
        self.binary(0)
    }
    /// A place where an operator on a new line still belongs to the expression.
    fn binop(&mut self) -> Option<(&'static str, u8)> {
        let t = self.peek();
        let r = match &t.t {
            T::Id(s) => match &**s { "or" => ("or", 1), "and" => ("and", 2), "in" => ("in", 4), "is" => ("is", 4), _ => return None },
            T::Sym(s) => match *s {
                "==" | "!=" | "<" | "<=" | ">" | ">=" => (*s, 4),
                "??" => ("??", 5),
                ".." => ("..", 6), "..=" => ("..=", 6),
                "+" | "-" => (*s, 7),
                "*" | "/" | "%" => (*s, 8),
                _ => return None,
            },
            _ => return None,
        };
        if t.nl && matches!(r.0, "-" | "*" | "<") { return None }
        Some(r)
    }
    fn binary(&mut self, min: u8) -> P<Ex> {
        let start = self.peek().start;
        let mut l = if self.is_id("not") && min <= 3 {
            self.next();
            let e = self.binary(4)?;
            self.ex(ExK::Not(e), start)
        } else { self.unary()? };
        while let Some((op, lv)) = self.binop() {
            if lv < min { break }
            self.next();
            l = match op {
                "is" => { let p = self.hpat()?; self.ex(ExK::Is(l, p), start) }
                ".." | "..=" => {
                    let t = self.peek();
                    let r = if matches!(t.t, T::Sym("]" | ")" | "{")) { None } else { Some(self.binary(7)?) };
                    self.ex(ExK::Range(Some(l), r, op == "..="), start)
                }
                "??" => { let r = if self.is_id("fail") { self.expr()? } else { self.binary(lv)? }; self.ex(ExK::Bin(op, l, r), start) }
                _ => { let r = self.binary(lv + 1)?; self.ex(ExK::Bin(op, l, r), start) }
            };
        }
        Ok(l)
    }
    fn unary(&mut self) -> P<Ex> {
        let start = self.peek().start;
        if self.eat("-") { let e = self.unary()?; return Ok(self.ex(ExK::Neg(e), start)) }
        if self.eat("..") { let e = self.binary(7)?; return Ok(self.ex(ExK::Range(None, Some(e), false), start)) }
        let mut e = self.atom()?;
        loop {
            let t = self.peek();
            e = match t.t {
                T::Sym("(") if !t.nl => { let a = self.args()?; self.ex(ExK::Call(e, a), start) }
                T::Sym("[") if !t.nl => {
                    self.next();
                    let i = self.inner(|r| r.expr())?;
                    self.expect("]")?;
                    self.ex(ExK::Index(e, i), start)
                }
                T::Sym("." | "?.") => { self.next(); let f = self.ident("a name after the dot")?; self.ex(ExK::Field(e, f, t.t == T::Sym("?.")), start) }
                _ => return Ok(e),
            };
        }
    }
    /// Reads something inside brackets, where lambdas are allowed again.
    fn inner<X>(&mut self, f: impl FnOnce(&mut Self) -> P<X>) -> P<X> {
        let old = std::mem::replace(&mut self.no_lambda, false);
        let r = f(self);
        self.no_lambda = old;
        r
    }
    fn args(&mut self) -> P<Vec<Arg>> {
        self.expect("(")?;
        self.inner(|r| {
            let mut v = vec![];
            while !r.eat(")") {
                let name = match r.peek().t { T::Id(n) if r.peek2().t == T::Sym(":") => { r.next(); r.next(); Some(n) } _ => None };
                v.push(Arg { name, value: r.expr()? });
                if !r.eat(",") && !r.is(")") { return r.wrong("`,` or `)`") }
            }
            Ok(v)
        })
    }
    fn atom(&mut self) -> P<Ex> {
        let t = self.peek();
        let st = t.start;
        match t.t.clone() {
            T::Num(n) => { self.next(); Ok(self.ex(ExK::Int(n), st)) }
            T::Flt(n) => { self.next(); Ok(self.ex(ExK::Float(n), st)) }
            T::Str => self.text(),
            T::Quote => { let q = self.quote(None, st)?; Ok(self.ex(ExK::Quote(q), st)) }
            T::Sym("(") => {
                self.next();
                let mut v = vec![];
                let mut comma = false;
                self.inner(|r| {
                    while !r.eat(")") { v.push(r.expr()?); comma = r.eat(","); if !comma && !r.is(")") { return r.wrong("`)`") } }
                    Ok(())
                })?;
                Ok(match v.len() { 0 => self.ex(ExK::Unit, st), 1 if !comma => v.pop().unwrap(), _ => self.ex(ExK::Tuple(v), st) })
            }
            T::Sym("[") => {
                self.next();
                self.inner(|r| {
                    let mut v = vec![];
                    while !r.eat("]") {
                        v.push(r.expr()?);
                        if v.len() == 1 && r.eat_id("for") {
                            let pat = r.hpat()?;
                            if !r.eat_id("in") { return r.wrong("`in`") }
                            let source = r.expr()?;
                            let cond = if r.eat_id("if") { Some(r.expr()?) } else { None };
                            r.expect("]")?;
                            return Ok(r.ex(ExK::Comp { item: v.pop().unwrap(), pat, source, cond }, st));
                        }
                        if !r.eat(",") && !r.is("]") { return r.wrong("`,` or `]`") }
                    }
                    Ok(r.ex(ExK::List(v), st))
                })
            }
            T::Sym("{") => self.block(),
            T::Id(n) => {
                if n.starts_with(char::is_uppercase) {
                    self.next();
                    let mut name = n.to_string();
                    let q = self.peek();
                    if q.t == T::Quote && q.start == t.end { let q = self.quote(Some(n), st)?; return Ok(self.ex(ExK::Quote(q), st)) }
                    while self.is(".") && matches!(self.peek2().t, T::Id(x) if x.starts_with(char::is_uppercase)) { self.next(); name = name + "." + &self.ident("a name")? }
                    let q = self.peek();
                    if q.t == T::Sym("(") && !q.nl { let a = self.args()?; return Ok(self.ex(ExK::Make(name.into(), a), st)) }
                    return Ok(self.ex(ExK::Cap(name.into()), st));
                }
                self.next();
                match &*n {
                    "true" => return Ok(self.ex(ExK::Bool(true), st)),
                    "false" => return Ok(self.ex(ExK::Bool(false), st)),
                    "none" => return Ok(self.ex(ExK::None, st)),
                    "some" => { self.expect("(")?; let e = self.inner(|r| r.expr())?; self.expect(")")?; return Ok(e) }
                    "map" if self.is("{") => {
                        self.next();
                        return self.inner(|r| {
                            let mut v = vec![];
                            while !r.eat("}") { let k = r.expr()?; r.expect(":")?; v.push((k, r.expr()?)); r.eat(","); }
                            Ok(r.ex(ExK::Map(v), st))
                        });
                    }
                    "if" => {
                        let c = self.guard()?;
                        let a = self.block()?;
                        let b = if self.eat_id("else") { Some(if self.is_id("if") { self.atom()? } else { self.block()? }) } else { None };
                        return Ok(self.ex(ExK::If(c, a, b), st));
                    }
                    "match" => {
                        let v = self.guard()?;
                        self.expect("{")?;
                        let mut arms = vec![];
                        while !self.eat("}") {
                            let p = self.hpat()?;
                            let g = if self.eat_id("if") { Some(self.guard()?) } else { None };
                            self.expect("=>")?;
                            let e = self.inner(|r| r.stmt())?;
                            arms.push((p, g, e));
                            self.eat(",");
                        }
                        return Ok(self.ex(ExK::Match(v, arms), st));
                    }
                    "attempt" => { let b = self.block()?; return Ok(self.ex(ExK::Attempt(b), st)) }
                    "fail" | "warn" => return self.report(if &*n == "fail" { "fail" } else { "warn" }, st),
                    "info" if self.peek().t == T::Str => return self.report("info", st),
                    "return" => {
                        let t = self.peek();
                        let v = if t.nl || matches!(t.t, T::Sym("}" | "," | ";")) { None } else { Some(self.expr()?) };
                        return Ok(self.ex(ExK::Return(v), st));
                    }
                    "break" => return Ok(self.ex(ExK::Break, st)),
                    "continue" => return Ok(self.ex(ExK::Continue, st)),
                    _ => {}
                }
                if RESERVED.contains(&&*n) { return Err(Box::new(Diag::error(format!("`{n}` cannot be used here"), self.sp(&t)))) }
                Ok(self.ex(ExK::Var(n), st))
            }
            _ => self.wrong("a value"),
        }
    }
    fn guard(&mut self) -> P<Ex> {
        let old = std::mem::replace(&mut self.no_lambda, true);
        let r = self.expr();
        self.no_lambda = old;
        r
    }
    fn report(&mut self, level: &'static str, st: usize) -> P<Ex> {
        let msg = self.expr()?;
        let mut r = ReportEx { level, msg, at: None, notes: vec![], helps: vec![], fixes: vec![], code: None, label: None };
        loop {
            let t = self.peek();
            let T::Id(w) = &t.t else { break };
            // the same words can also be ordinary names
            if t.nl && matches!(self.peek2().t, T::Sym("(" | "=" | "." | ":" | "[")) { break }
            match &**w {
                "at" => { self.next(); r.at = Some(self.expr()?) }
                "note" => { self.next(); let n = self.expr()?; let a = if self.eat_id("at") { Some(self.expr()?) } else { None }; r.notes.push((n, a)) }
                "help" => { self.next(); let h = self.expr()?; r.helps.push(h) }
                "fix" => { self.next(); let a = self.expr()?; if !self.eat_id("with") { return self.wrong("`with`") } let b = self.expr()?; r.fixes.push((a, b)) }
                "code" => { self.next(); r.code = Some(self.expr()?) }
                "label" => { self.next(); r.label = Some(self.expr()?) }
                _ => break,
            }
        }
        Ok(self.ex(ExK::Report(Box::new(r)), st))
    }
    fn block(&mut self) -> P<Ex> {
        let st = self.expect("{")?.start;
        let b = self.inner(|r| {
            let mut v = vec![];
            while !r.eat("}") { v.push(r.stmt()?); r.eat(";"); r.eat(","); }
            Ok(v)
        })?;
        Ok(self.ex(ExK::Block(b), st))
    }
    fn stmt(&mut self) -> P<Ex> {
        let t = self.peek();
        let st = t.start;
        if let T::Id(n) = &t.t {
            match &**n {
                "let" => { self.next(); let p = self.hpat()?; self.expect("=")?; let e = self.expr()?; return Ok(self.ex(ExK::Let(p, e), st)) }
                "var" => { self.next(); let p = self.small("a name")?; self.expect("=")?; let e = self.expr()?; return Ok(self.ex(ExK::Var2(p, e), st)) }
                "for" => {
                    self.next();
                    let p = self.hpat()?;
                    if !self.eat_id("in") { return self.wrong("`in`") }
                    let s = self.guard()?;
                    let b = self.block()?;
                    return Ok(self.ex(ExK::For(p, s, b), st));
                }
                "while" => { self.next(); let c = self.guard()?; let b = self.block()?; return Ok(self.ex(ExK::While(c, b), st)) }
                "visit" if matches!(self.peek2().t, T::Id(_)) => { self.next(); let e = self.expr()?; return Ok(self.ex(ExK::Visit(e), st)) }
                "declare" if matches!(self.peek2().t, T::Id(_)) => {
                    self.next();
                    let e = self.expr()?;
                    let ty = self.eat_id("as") && self.eat_id("type");
                    return Ok(self.ex(ExK::Declare(e, ty), st));
                }
                "inside" if self.peek2().t == T::Sym("{") => { self.next(); let b = self.block()?; return Ok(self.ex(ExK::Inside(b), st)) }
                _ => {}
            }
        }
        let e = self.expr()?;
        if self.is("=") && !self.peek().nl { self.next(); let v = self.expr()?; return Ok(self.ex(ExK::Set(e, v), st)) }
        Ok(e)
    }
    fn hpat(&mut self) -> P<HPat> {
        let t = self.peek();
        Ok(match t.t.clone() {
            T::Num(_) | T::Flt(_) | T::Str | T::Sym("-") => HPat::Value(self.unary()?),
            T::Quote => HPat::Quote(self.quote(None, t.start)?),
            T::Sym("(") => {
                self.next();
                let mut v = vec![];
                while !self.eat(")") { v.push(self.hpat()?); if !self.eat(",") && !self.is(")") { return self.wrong("`)`") } }
                if v.len() == 1 { v.pop().unwrap() } else { HPat::Tuple(v) }
            }
            T::Sym("[") => {
                self.next();
                let (mut v, mut rest) = (vec![], None);
                while !self.eat("]") {
                    if self.eat("..") { rest = Some(if self.is("]") { None } else { Some(self.small("a name")?) }) } else { v.push(self.hpat()?) }
                    if !self.eat(",") && !self.is("]") { return self.wrong("`]`") }
                }
                HPat::List(v, rest)
            }
            T::Id(n) => {
                self.next();
                match &*n {
                    "_" => HPat::Any,
                    "none" => HPat::None,
                    "true" | "false" => HPat::Value(self.ex(ExK::Bool(&*n == "true"), t.start)),
                    "some" => { self.expect("(")?; let p = self.hpat()?; self.expect(")")?; HPat::Some(Box::new(p)) }
                    _ if n.starts_with(char::is_uppercase) => {
                        let q = self.peek();
                        if q.t == T::Quote && q.start == t.end { return Ok(HPat::Quote(self.quote(Some(n), t.start)?)) }
                        let mut name = n.to_string();
                        while self.is(".") { self.next(); name = name + "." + &self.ident("a name")? }
                        let args = if self.is("(") && !self.peek().nl {
                            self.next();
                            let mut v = vec![];
                            while !self.eat(")") {
                                if self.eat("...") || self.eat("…") { self.eat(","); continue }
                                let l = match self.peek().t { T::Id(n) if self.peek2().t == T::Sym(":") => { self.next(); self.next(); Some(n) } _ => None };
                                v.push((l, self.hpat()?));
                                if !self.eat(",") && !self.is(")") { return self.wrong("`,` or `)`") }
                            }
                            Some(v)
                        } else { None };
                        HPat::Node { name: name.into(), args }
                    }
                    w if RESERVED.contains(&w) => return Err(Box::new(Diag::error(format!("`{n}` is a reserved word"), self.sp(&t)))),
                    _ => HPat::Bind(n),
                }
            }
            _ => return self.wrong("a pattern"),
        })
    }
    fn ty(&mut self) -> P<TyEx> {
        let t = self.peek();
        let mut r = match t.t.clone() {
            T::Num(n) => { self.next(); TyEx { name: n.to_string().into(), args: vec![], span: self.sp(&t) } }
            T::Sym("(") => {
                self.next();
                let mut v = vec![];
                while !self.eat(")") { v.push(self.ty()?); if !self.eat(",") && !self.is(")") { return self.wrong("`)`") } }
                if self.eat("->") { v.push(self.ty()?); TyEx { name: "fn".into(), args: v, span: self.span(t.start) } }
                else if v.len() == 1 { v.pop().unwrap() } else { TyEx { name: "()".into(), args: v, span: self.span(t.start) } }
            }
            T::Id(_) => {
                let n = self.path()?;
                let mut v = vec![];
                if self.eat("<") { while !self.eat(">") { v.push(self.ty()?); if !self.eat(",") && !self.is(">") { return self.wrong("`>`") } } }
                TyEx { name: n, args: v, span: self.span(t.start) }
            }
            _ => return self.wrong("a type"),
        };
        while self.eat("?") { r = TyEx { name: "option".into(), args: vec![r], span: self.span(t.start) } }
        Ok(r)
    }
    fn params(&mut self) -> P<Vec<Param>> { self.params_of(false) }
    fn params_of(&mut self, external: bool) -> P<Vec<Param>> {
        self.expect("(")?;
        let mut v = vec![];
        while !self.eat(")") {
            if external && self.eat("...") { v.push(Param { name: "...".into(), ty: TyEx { name: "any".into(), args: vec![], span: Span::default() }, default: None }); self.expect(")")?; break }
            let name = self.small("a parameter")?;
            let ty = if self.eat(":") { self.ty()? } else { TyEx { name: "any".into(), args: vec![], span: Span::default() } };
            let default = if self.eat("=") { Some(self.expr()?) } else { None };
            v.push(Param { name, ty, default });
            if !self.eat(",") && !self.is(")") { return self.wrong("`,` or `)`") }
        }
        Ok(v)
    }
    fn func(&mut self, memo: bool) -> P<Func> {
        let st = self.peek().start;
        let name = self.small("a name for the function")?;
        let params = self.params()?;
        let result = if self.eat("->") { Some(self.ty()?) } else { None };
        if self.is_id("starts") { self.next(); self.expr()?; }
        let body = if self.eat("=") { self.expr()? } else { self.block()? };
        Ok(Func { name, params, result, body, memo, span: self.span(st) })
    }

    // ----- patterns of the grammar -----

    fn pattern(&mut self, col: usize) -> P<Pat> {
        let st = self.peek().start;
        self.eat("|");
        let mut v = vec![self.sequence(col)?];
        while self.is("|") { self.next(); v.push(self.sequence(col)?) }
        Ok(if v.len() == 1 { v.pop().unwrap() } else { Pat { k: PatK::Alt(v), span: self.span(st) } })
    }
    fn sequence(&mut self, col: usize) -> P<Pat> {
        let st = self.peek().start;
        let mut v = vec![];
        loop {
            let t = self.peek();
            if t.nl && t.col <= col && !v.is_empty() { break }
            match &t.t {
                T::Str | T::Sym("(" | "&" | "!" | "~") => {}
                T::Id(s) if !matches!(&**s, "when" | "as" | "else") => {}
                _ => break,
            }
            v.push(self.piece(col)?);
        }
        if v.is_empty() { return self.wrong("a pattern, such as `\"text\"` or `name:Rule`") }
        Ok(if v.len() == 1 { v.pop().unwrap() } else { Pat { k: PatK::Seq(v), span: self.span(st) } })
    }
    fn piece(&mut self, col: usize) -> P<Pat> {
        let t = self.peek();
        let st = t.start;
        if self.eat("~") { return Ok(Pat { k: PatK::Joined, span: self.span(st) }) }
        if self.eat("&") { let p = self.postfix(col)?; return Ok(Pat { k: PatK::And(Box::new(p)), span: self.span(st) }) }
        if self.eat("!") { let p = self.postfix(col)?; return Ok(Pat { k: PatK::Not(Box::new(p)), span: self.span(st) }) }
        if let T::Id(n) = &t.t && self.peek2().t == T::Sym(":") {
            if RESERVED.contains(&&**n) { return Err(Box::new(Diag::error(format!("`{n}` is a reserved word and cannot be a label"), self.sp(&t)).help(if &**n == "else" { "the documentation uses `otherwise`" } else { "choose another word" }))) }
            self.next(); self.next();
            let p = self.postfix(col)?;
            return Ok(Pat { k: PatK::Label(n.clone(), Box::new(p)), span: self.span(st) });
        }
        self.postfix(col)
    }
    fn postfix(&mut self, col: usize) -> P<Pat> {
        let st = self.peek().start;
        let mut p = self.pat_atom(col)?;
        loop {
            let t = self.peek();
            if t.nl && t.col <= col { break }
            let k = match t.t {
                T::Sym("?") => { self.next(); PatK::Opt(Box::new(p)) }
                T::Sym("*") => { self.next(); PatK::Star(Box::new(p)) }
                T::Sym("+") => { self.next(); PatK::Plus(Box::new(p)) }
                T::Sym(",") if matches!(self.peek2().t, T::Sym("*" | "+")) => {
                    self.next();
                    let min = self.next().t == T::Sym("+");
                    let sep = Pat { k: PatK::Lit { text: ",".into(), soft: false }, span: self.sp(&t) };
                    PatK::List { item: Box::new(p), sep: Box::new(sep), min: min as usize, trailing: Trailing::Forbid }
                }
                T::Id(ref w) if &**w == "without" => {
                    self.next();
                    let mut v = vec![];
                    loop {
                        v.push(if self.peek().t == T::Str { self.plain()? } else { self.path()? });
                        // a comma can also belong to the list around this pattern
                        let old = self.pos;
                        if !(self.eat(",") && matches!(self.peek().t, T::Str | T::Id(_)) && { let s = self.peek(); matches!(&s.t, T::Id(n) if n.starts_with(char::is_uppercase)) || (s.t == T::Str && { let _ = self.plain()?; let y = !self.is(",") && !self.is(")"); self.go(s.start); y }) }) { self.go(old); break }
                    }
                    PatK::Without(Box::new(p), v)
                }
                T::Id(ref w) if &**w == "except" => { self.next(); let mut v = vec![self.pat_atom(col)?]; while self.eat("|") { v.push(self.pat_atom(col)?) } let s = self.span(st); PatK::Except(Box::new(p), Box::new(Pat { k: PatK::Alt(v), span: s })) }
                T::Id(ref w) if &**w == "else" && self.peek2().t == T::Str => { self.next(); let m = self.text()?; PatK::Else(Box::new(p), m) }
                _ => break,
            };
            p = Pat { k, span: self.span(st) };
        }
        Ok(p)
    }
    fn pat_atom(&mut self, col: usize) -> P<Pat> {
        let t = self.peek();
        let st = t.start;
        let k = match t.t.clone() {
            T::Str => {
                let text = self.plain()?;
                if text.is_empty() { return err("an empty text matches nothing", self.span(st)) }
                if self.is("..") {
                    self.next();
                    let b = self.plain()?;
                    PatK::Range(text.chars().next().unwrap(), b.chars().next().unwrap_or('\0'))
                } else { PatK::Lit { text, soft: false } }
            }
            T::Sym("(") => { self.next(); let p = self.pattern(col)?; self.expect(")")?; return Ok(Pat { k: p.k, span: self.span(st) }) }
            T::Id(n) if n.starts_with(char::is_uppercase) => {
                self.next();
                let mut case = None;
                if self.is(".") { self.next(); case = Some(self.upper("the name of a case")?) }
                let mut args = vec![];
                let q = self.peek();
                if q.t == T::Sym("<") && q.start == t.end { self.next(); loop { args.push(self.pattern(col)?); if !self.eat(",") { break } } self.expect(">")?; }
                PatK::Ref { name: n, case, args }
            }
            T::Id(n) => {
                self.next();
                match &*n {
                    "soft" => PatK::Lit { text: self.plain()?, soft: true },
                    "list" => {
                        self.expect("(")?;
                        let item = self.pattern(col)?;
                        self.expect(",")?;
                        let sep = self.pattern(col)?;
                        let (mut min, mut trailing) = (0, Trailing::Forbid);
                        while self.eat(",") {
                            let o = self.ident("`min` or `trailing`")?;
                            self.expect(":")?;
                            match (&*o, self.next().t) {
                                ("min", T::Num(n)) => min = n as usize,
                                ("trailing", T::Id(w)) => trailing = match &*w { "allow" => Trailing::Allow, "require" => Trailing::Require, "forbid" => Trailing::Forbid, _ => return err("`trailing` is `forbid`, `allow` or `require`", self.span(st)) },
                                _ => return err("a list has the options `min: number` and `trailing: allow`", self.span(st)),
                            }
                        }
                        self.expect(")")?;
                        PatK::List { item: Box::new(item), sep: Box::new(sep), min, trailing }
                    }
                    "until" => PatK::Call(n, vec![self.pat_atom(col)?]),
                    "indented" | "aligned" | "same" | "category" => {
                        self.expect("(")?;
                        let p = if &*n == "same" { let s = self.small("a label")?; Pat { k: PatK::Word(s), span: self.span(st) } } else { self.pattern(col)? };
                        self.expect(")")?;
                        PatK::Call(n, vec![p])
                    }
                    "digit" | "hex_digit" | "octal_digit" | "binary_digit" | "letter" | "upper" | "lower" | "ident_start" | "ident_continue" | "space" | "newline" | "any" | "end" | "balanced" => PatK::Word(n),
                    _ => return Err(Box::new(Diag::error(format!("there is no pattern called `{n}`"), self.sp(&t)).help(if self.is(":") { "a label must be directly before its pattern" } else { "rules and tokens start with a capital letter; put plain text in quotes" }))),
                }
            }
            _ => return self.wrong("a pattern"),
        };
        Ok(Pat { k, span: self.span(st) })
    }
    fn case_body(&mut self, name: S, rank: i8, st: usize, col: usize) -> P<Case> {
        let pat = self.pattern(col)?;
        let when = if self.eat_id("when") { Some(self.guard()?) } else { None };
        let meaning = if self.eat("=>") { Some(self.expr()?) } else { None };
        Ok(Case { name, pat, when, meaning, rank, span: self.span(st) })
    }
    fn case(&mut self) -> P<Case> {
        let t = self.peek();
        let mut rank = 0;
        if matches!(self.peek2().t, T::Id(_)) { if self.eat_id("prefer") { rank = 1 } else if self.eat_id("avoid") { rank = -1 } }
        let name = self.upper("the name of a case")?;
        self.expect("=")?;
        self.case_body(name, rank, t.start, t.col)
    }
    fn operators(&mut self) -> P<Vec<OpLevel>> {
        self.expect("{")?;
        let mut v = vec![];
        while !self.eat("}") {
            let t = self.peek();
            let w = self.ident("`left`, `right`, `none`, `chain`, `prefix` or `postfix`")?;
            let fix = match &*w {
                "left" => Fix::Left, "right" => Fix::Right, "none" => Fix::None, "chain" => Fix::Chain, "prefix" => Fix::Prefix, "postfix" => Fix::Postfix,
                "declared" => return self.not_yet("operators that programs declare themselves", &t),
                _ => return Err(Box::new(Diag::error(format!("`{w}` is not a kind of operator"), self.sp(&t)).help("a line starts with `left`, `right`, `none`, `chain`, `prefix` or `postfix`"))),
            };
            let mut entries = vec![];
            loop {
                let t = self.peek();
                let (mut words, mut case) = (vec![], None);
                if t.t == T::Str { while self.peek().t == T::Str { words.push(self.plain()?) } } else { case = Some(self.upper("an operator in quotes, or the name of a case")?) }
                let meaning = if self.eat("=>") { Some(self.expr()?) } else { None };
                entries.push(OpEntry { words, case, meaning, span: self.span(t.start) });
                if !self.eat(",") { break }
            }
            v.push(OpLevel { fix, entries });
        }
        Ok(v)
    }
    fn rule(&mut self, tight: bool, st: usize, col: usize) -> P<Rule> {
        let name = self.upper("the name of a rule")?;
        let mut params = vec![];
        if self.eat("<") { loop { params.push(self.upper("a parameter")?); if !self.eat(",") { break } } self.expect(">")?; }
        let title = if self.peek().t == T::Str { Some(self.plain()?) } else { None };
        let mut r = Rule { name: name.clone(), title, params, tight, single: false, cases: vec![], table: vec![], span: self.span(st) };
        if self.eat("=") { r.single = true; r.cases.push(self.case_body(name, 0, st, col)?); return Ok(r) }
        self.expect("{")?;
        while !self.eat("}") {
            if self.is_id("operators") { self.next(); let t = self.operators()?; r.table.extend(t); continue }
            let c = self.case()?;
            if let Some(o) = r.cases.iter().find(|o| o.name == c.name) { return Err(Box::new(Diag::error(format!("there are two cases called `{}.{}`", r.name, c.name), c.span).note("the first one is here", o.span))) }
            r.cases.push(c);
        }
        Ok(r)
    }

    // ----- settings -----

    fn not_yet<X>(&mut self, what: &str, t: &Tok) -> P<X> {
        Err(Box::new(Diag::error(format!("not implemented yet: {what}"), self.sp(t)).help("docs/status.md lists what this version of Ling can do")))
    }
    fn settings(&mut self) -> P<Vec<Setting>> {
        self.expect("{")?;
        let mut v = vec![];
        while !self.eat("}") {
            let t = self.peek();
            let name = self.path()?;
            let arg = if self.is("(") { self.next(); let a = self.path()?; self.expect(")")?; Some(a) } else { None };
            let mut s = Setting { name, arg, values: vec![], sub: vec![], span: self.sp(&t) };
            if self.is("{") { s.sub = self.settings()? } else {
                self.expect(":")?;
                loop {
                    let w = self.peek();
                    if matches!(&w.t, T::Id(x) if &**x == "warn" || &**x == "fail") { self.next(); let T::Id(x) = w.t else { unreachable!() }; s.values.push(self.ex(ExK::Var(x), w.start)) }
                    else if self.peek().t == T::Sym("(") || self.peek2().t == T::Sym("=>") { s.values.push(self.expr()?) } else { s.values.push(self.binary(1)?) }
                    if self.is("{") && !self.peek().nl { s.sub = self.settings()? }
                    if !self.is(",") { break }
                    // `a: 1, b: 2` on one line are two settings
                    let old = self.pos;
                    self.next();
                    if matches!(self.peek().t, T::Id(_)) && self.peek2().t == T::Sym(":") { let _ = old; break }
                }
            }
            s.span = self.span(t.start);
            self.eat(","); self.eat(";");
            v.push(s);
        }
        Ok(v)
    }
    fn skip_block(&mut self) -> P<()> {
        let t = self.expect("{")?;
        let mut depth = 1;
        while depth > 0 {
            match self.peek().t {
                T::Str => { self.plain()?; continue }
                T::Quote => { self.quote(None, 0)?; continue }
                T::Eof => return err("this `{` is never closed", self.sp(&t)),
                T::Sym("{") => depth += 1, T::Sym("}") => depth -= 1,
                _ => {}
            }
            self.next();
        }
        Ok(())
    }
    fn unused(&mut self, what: &str, t: &Tok) { let s = self.sp(t); self.notes.push(Diag::warning(format!("not implemented yet: {what}; this part is ignored"), s)) }

    fn types(&mut self) -> P<()> {
        self.expect("{")?;
        while !self.eat("}") {
            let t = self.peek();
            let word = self.ident("a setting")?;
            match (&*word, &self.peek().t) {
                ("type", T::Id(_)) => {
                    let n = self.ident("a name")?;
                    let mut ps = vec![];
                    if self.eat("<") { loop { ps.push(self.ident("a type parameter")?); if !self.eat(",") { break } } self.expect(">")?; }
                    self.expect("=")?;
                    let ty = self.ty()?;
                    let s = self.span(t.start);
                    self.def.user_types.retain(|u| u.0 != n);
                    self.def.user_types.push((n, ps, ty, s));
                }
                ("literal", T::Id(_)) => {
                    let n = self.ident("`integer` or `decimal`")?;
                    self.expect(":")?;
                    let ty = self.ty()?;
                    self.def.literals.retain(|l| l.0 != n);
                    self.def.literals.push((n, ty));
                    if self.eat(",") { self.ident("`fixed`")?; }
                }
                ("convert", T::Id(_) | T::Sym("(")) => {
                    let mut chain = vec![self.ty()?];
                    let mut both = false;
                    while self.is("->") || self.is("<->") { both |= self.next().t == T::Sym("<->"); chain.push(self.ty()?) }
                    self.expect(":")?;
                    let how = match self.peek().t { T::Id(w) if &*w == "implicit" => { self.next(); Conversion::Implicit } T::Id(w) if &*w == "explicit" => { self.next(); Conversion::Explicit } _ => Conversion::Code(self.expr()?) };
                    if self.is_id("when") { return self.not_yet("conversions with a condition", &t) }
                    let s = self.span(t.start);
                    for i in 0..chain.len() { for j in i + 1..chain.len() {
                        self.def.conversions.push((chain[i].clone(), chain[j].clone(), how.clone(), s));
                        if both { self.def.conversions.push((chain[j].clone(), chain[i].clone(), how.clone(), s)) }
                    } }
                }
                ("derive", T::Id(_)) => return self.not_yet("`derive`", &t),
                _ => {
                    self.go(t.start);
                    let mut one = self.one_setting()?;
                    self.def.settings.entry("types".into()).or_default().append(&mut one);
                }
            }
            self.eat(",");
        }
        Ok(())
    }
    /// One line of a settings block that is otherwise read by hand.
    fn one_setting(&mut self) -> P<Vec<Setting>> {
        let t = self.peek();
        let name = self.path()?;
        let mut s = Setting { name, arg: None, values: vec![], sub: vec![], span: self.sp(&t) };
        if self.is("{") { s.sub = self.settings()? } else {
            self.expect(":")?;
            loop {
                s.values.push(self.binary(1)?);
                if self.is("{") && !self.peek().nl { s.sub = self.settings()? }
                if !self.eat(",") { break }
            }
        }
        s.span = self.span(t.start);
        Ok(vec![s])
    }
    fn library(&mut self) -> P<()> {
        self.expect("{")?;
        while !self.eat("}") {
            let t = self.peek();
            let w = self.ident("`fn`, `extern fn`, `prelude`, `module` or `include`")?;
            let item = match &*w {
                "prelude" => Lib::Prelude(self.join_dir()?, self.span(t.start)),
                "module" => { let n = self.plain()?; self.expect("=")?; Lib::Module(n, self.join_dir()?, self.span(t.start)) }
                "include" => Lib::Include(self.path()?, self.span(t.start)),
                "extern" | "fn" => {
                    if &*w == "extern" && !self.eat_id("fn") { return self.wrong("`fn`") }
                    let name = self.ident("a name")?;
                    let mut ps: Vec<(S, TyEx)> = self.params_of(&*w == "extern")?.into_iter().map(|p| (p.name, p.ty)).collect();
                    let variadic = ps.last().is_some_and(|p| &*p.0 == "...");
                    if variadic { ps.pop(); }
                    let result = if self.eat("->") { Some(self.ty()?) } else { None };
                    if &*w == "extern" {
                        let library = if self.eat_id("from") { Some(self.plain()?) } else { None };
                        let symbol = if self.eat("=") { self.plain()? } else { name.clone() };
                        Lib::Extern { name, symbol, params: ps, result, library, variadic, span: self.span(t.start) }
                    } else { self.expect("=")?; let body = self.expr()?; Lib::Func { name, params: ps, result, body, span: self.span(t.start) } }
                }
                "type" => return self.not_yet("types in a `library` block", &t),
                _ => { self.go(t.start); return self.wrong("`fn`, `extern fn`, `prelude`, `module` or `include`") }
            };
            self.def.library.push(item);
        }
        Ok(())
    }
    fn join_dir(&mut self) -> P<S> { let p = self.plain()?; Ok(self.dir.join(&*p).to_string_lossy().as_ref().into()) }

    // ----- tests -----

    fn test_src(&mut self) -> P<TestSrc> {
        let t = self.peek();
        match &t.t {
            T::Quote => Ok(TestSrc::Quote(self.quote(None, t.start)?)),
            T::Id(n) if n.starts_with(char::is_uppercase) => { let n = n.clone(); self.next(); Ok(TestSrc::Quote(self.quote(Some(n), t.start)?)) }
            _ => Ok(TestSrc::Text(self.expr()?)),
        }
    }
    fn test(&mut self, st: usize) -> P<()> {
        if self.eat_id("files") { let p = self.join_dir()?; self.def.test_files.push(p); return Ok(()) }
        let name = self.plain()?.to_string();
        let each = if self.eat_id("for") { let p = self.hpat()?; if !self.eat_id("in") { return self.wrong("`in`") } Some((p, self.expr()?)) } else { None };
        self.expect("{")?;
        let mut steps = vec![];
        while !self.eat("}") {
            let t = self.peek();
            let w = self.ident("a test, such as `run`, `reject` or `parse`")?;
            if &*w == "expect" {
                let e = self.expr()?;
                steps.push(TestStep { source: TestSrc::Text(e.clone()), kind: TestKind::Expect(e), span: self.span(t.start) });
                continue;
            }
            let source = self.test_src()?;
            let kind = if &*w == "accept" { TestKind::Accept } else {
                let v = self.ident("what should happen")?;
                match (&*w, &*v) {
                    ("run", "prints") => TestKind::Prints(self.expr()?),
                    ("run", "with") => { self.ident("`input`")?; let i = self.expr()?; self.ident("`prints`")?; TestKind::PrintsWithInput(i, self.expr()?) }
                    ("run", "exits") => TestKind::Exits(self.expr()?),
                    ("run", "stops") => { self.ident("`with`")?; TestKind::Stops(self.expr()?) }
                    ("reject", "with") => TestKind::Reject(self.expr()?),
                    ("reject", "at") => { let T::Num(l) = self.next().t else { return self.wrong("a line") }; self.expect(":")?; let T::Num(c) = self.next().t else { return self.wrong("a column") }; TestKind::RejectAt(l as u32, c as u32) }
                    ("warns", "with") => TestKind::Warns(self.expr()?),
                    ("parse", "like") => TestKind::ParseLike(self.test_src()?),
                    ("parse", "as") => TestKind::ParseAs(self.path()?),
                    ("type", "is") => { let s = self.peek().start; let e = self.src[s..].find('\n').map_or(self.src.len(), |i| s + i); self.go(e); TestKind::TypeIs(self.src[s..e].split("//").next().unwrap().trim().into()) }
                    ("optimize", "into") => TestKind::OptimizesTo(self.test_src()?),
                    ("format", "into") => TestKind::FormatsTo(self.test_src()?),
                    _ => return Err(Box::new(Diag::error(format!("`{w} … {v}` is not a test"), self.span(t.start)).help("docs/reference/testing.md lists every kind of test"))),
                }
            };
            steps.push(TestStep { source, kind, span: self.span(t.start) });
        }
        let span = self.span(st);
        self.def.tests.push(Test { name, each, steps, span });
        Ok(())
    }

    // ----- declarations -----

    fn hook_settings(&mut self) -> P<(S, u32, Option<S>)> {
        let (mut stage, mut level, mut code): (S, u32, Option<S>) = ("middle".into(), 1, None);
        while matches!(self.peek().t, T::Id(_)) && self.peek2().t == T::Sym(":") {
            let t = self.peek();
            match &*self.ident("")? {
                "stage" => { self.next(); stage = self.ident("a stage")? }
                "level" => { self.next(); if let T::Num(n) = self.next().t { level = n as u32 } }
                "code" => { self.next(); code = Some(self.plain()?) }
                _ => { self.go(t.start); break }
            }
        }
        Ok((stage, level, code))
    }
    fn item(&mut self) -> P<()> {
        let t = self.peek();
        let st = t.start;
        let word = self.ident("a declaration, such as `rule`")?;
        match &*word {
            "language" => {
                let name = self.upper("the name of the language")?.to_string();
                if self.is_id("extends") {
                    self.next();
                    let p = self.join_dir()?;
                    let at = self.span(st);
                    let own = self.def.files.clone();
                    read_file(Path::new(&*p), self.def, self.quotes, self.notes, self.load, at)?;
                    let _ = own;
                    self.def.header.clear();
                }
                self.def.name = name;
                if self.is("{") { self.def.header = self.settings()? }
            }
            "use" => {
                if self.peek().t == T::Str {
                    let p = self.join_dir()?;
                    if self.is_id("as") { let t = self.peek(); return self.not_yet("`use … as`", &t) }
                    let at = self.span(st);
                    read_file(Path::new(&*p), self.def, self.quotes, self.notes, self.load, at)?;
                } else {
                    let p = self.path()?;
                    let t = Tok { end: self.pos, ..t };
                    return self.not_yet(&format!("`use {p}`"), &t);
                }
            }
            "token" => {
                let name = self.upper("the name of a token")?;
                self.expect("=")?;
                let (mut pat, mut scan) = (None, None);
                if self.eat_id("scan") { scan = Some(self.small("a function")?) } else { pat = Some(self.pattern(t.col)?) }
                let mut conv = Conv::None;
                if self.eat_id("as") {
                    let f = self.ident("a conversion")?;
                    let (mut part, mut opts) = (None, vec![]);
                    if self.eat("(") {
                        while !self.eat(")") {
                            let n = self.ident("a label")?;
                            if self.eat(":") { let v = self.next(); opts.push((n, self.src[v.start..v.end].to_string())) } else if part.is_none() { part = Some(n) }
                            self.eat(",");
                        }
                    }
                    let opt = |k: &str| opts.iter().find(|o| &*o.0 == k).map(|o| o.1.clone());
                    conv = match &*f {
                        "int" => Conv::Int(part, opt("base").and_then(|b| b.parse().ok()).unwrap_or(10)),
                        "float" => Conv::Float(part),
                        "text" => Conv::Text(part, opt("escapes").map(|s| s.into())),
                        "char" => Conv::Char(part, opt("escapes").map(|s| s.into())),
                        "regex" => return self.not_yet("regular expressions", &t),
                        _ => Conv::Func(f),
                    };
                }
                let span = self.span(st);
                self.def.tokens.retain(|x| x.name != name);
                self.def.tokens.push(TokenDef { name, pat, scan, conv, span });
            }
            "skip" => {
                let s = if self.eat_id("nested") { Skip::Nested(self.plain()?, self.plain()?) } else if self.eat_id("doc") { Skip::Doc(self.pattern(t.col)?) } else { Skip::Pat(self.pattern(t.col)?) };
                self.def.skips.push(s);
            }
            "reserve" => loop { let s = self.plain()?; self.def.reserved.push(s); if !self.eat(",") { break } },
            "recover" => {
                let r = self.path()?;
                if !self.eat_id("at") { return self.wrong("`at`") }
                let mut v = vec![];
                loop { v.push(self.plain()?); if !self.eat(",") { break } }
                self.def.recover.push((r, v));
            }
            "tight" | "rule" => {
                let tight = &*word == "tight";
                if tight && !self.eat_id("rule") { return self.wrong("`rule`") }
                if !tight && self.peek2().t == T::Sym(".") {
                    // `rule Stmt.Fn "a function"`: only a title
                    self.path()?; self.plain()?;
                    return Ok(());
                }
                let r = self.rule(tight, st, t.col)?;
                if let Some(o) = self.def.rules.iter().find(|o| o.name == r.name) {
                    return Err(Box::new(Diag::error(format!("there are two rules called `{}`", r.name), r.span).note("the first one is here", o.span).help("put all cases into one rule, or write `extend rule` to add cases")));
                }
                self.def.rules.push(r);
            }
            "extend" => {
                if self.eat_id("operators") {
                    let n = self.upper("the name of a rule")?;
                    let at = self.span(st);
                    self.expect("{")?;
                    while !self.eat("}") {
                        let place = self.ident("`after` or `before`")?;
                        let sym = self.plain()?;
                        self.expect(":")?;
                        let from = self.peek().start;
                        let e = self.src[from..].find('\n').map_or(self.src.len(), |i| from + i);
                        // read the rest of the line as a table with one level
                        let line = format!("{{{}{}}}", " ".repeat(from.saturating_sub(1)), &self.src[from..e]);
                        let mut sub = Reader { src: &line, file: self.file, pos: 0, peeked: None, def: self.def, dir: self.dir.clone(), no_lambda: false, quotes: self.quotes, notes: self.notes, load: self.load };
                        let lv = sub.operators()?;
                        self.go(e);
                        let Some(r) = self.def.rules.iter_mut().find(|r| r.name == n) else { return err(format!("there is no rule `{n}`"), at) };
                        let Some(i) = r.table.iter().position(|l| l.entries.iter().any(|e| e.words.first() == Some(&sym))) else { return err(format!("`{n}` has no operator `{sym}`"), at) };
                        let i = if &*place == "after" { i + 1 } else { i };
                        r.table.splice(i..i, lv);
                    }
                } else {
                    if !self.eat_id("rule") { return self.wrong("`rule` or `operators`") }
                    let r = self.rule(false, st, t.col)?;
                    let Some(o) = self.def.rules.iter_mut().find(|o| o.name == r.name) else { return err(format!("there is no rule `{}` to extend", r.name), r.span) };
                    for c in r.cases {
                        if o.cases.iter().any(|x| x.name == c.name) { return Err(Box::new(Diag::error(format!("`{}` already has a case `{}`", o.name, c.name), c.span).help(format!("write `replace {}.{} = …` to change it", o.name, c.name)))) }
                        o.cases.push(c);
                    }
                    o.table.extend(r.table);
                }
            }
            "replace" => {
                if self.eat_id("token") { self.go(self.pos); let e = self.src[..self.pos].rfind("token").unwrap(); self.go(e); return self.item() }
                if self.eat_id("rule") {
                    let r = self.rule(false, st, t.col)?;
                    let Some(o) = self.def.rules.iter_mut().find(|o| o.name == r.name) else { return err(format!("there is no rule `{}` to replace", r.name), r.span) };
                    *o = r;
                    return Ok(());
                }
                let rn = self.upper("a rule")?;
                self.expect(".")?;
                let cn = self.upper("a case")?;
                self.expect("=")?;
                let c = self.case_body(cn.clone(), 0, st, t.col)?;
                let found = self.def.rules.iter_mut().find(|r| r.name == rn).and_then(|r| r.cases.iter_mut().find(|c| c.name == cn));
                match found { Some(o) => *o = c, None => return err(format!("there is no case `{rn}.{cn}` to replace"), c.span) }
            }
            "remove" => {
                if self.eat_id("tests") { self.def.tests.clear(); return Ok(()) }
                let p = self.path()?;
                let (r, c) = p.split_once('.').unwrap_or((&p, ""));
                let at = self.span(st);
                let Some(i) = self.def.rules.iter().position(|x| &*x.name == r) else { return err(format!("there is no rule `{r}`"), at) };
                if c.is_empty() { self.def.rules.remove(i); } else {
                    let n = self.def.rules[i].cases.len();
                    self.def.rules[i].cases.retain(|x| &*x.name != c);
                    if n == self.def.rules[i].cases.len() { return err(format!("there is no case `{p}`"), at) }
                }
            }
            "construct" => {
                let name = self.upper("the name of a construct")?;
                let params = self.params()?;
                let mut c = Construct { name, params, scope: None, ty: None, lower: None, span: self.span(st) };
                self.expect("{")?;
                while !self.eat("}") {
                    match &*self.ident("`scope`, `type` or `lower`")? {
                        "scope" => c.scope = Some(self.block()?), "type" => c.ty = Some(self.block()?), "lower" => c.lower = Some(self.block()?),
                        w => return err(format!("a construct has the parts `scope`, `type` and `lower`, not `{w}`"), self.span(st)),
                    }
                }
                if c.lower.is_none() { return Err(Box::new(Diag::error(format!("the construct `{}` has no `lower` part", c.name), c.span).help("`lower { … }` says what it turns into"))) }
                self.def.constructs.push(c);
            }
            "fn" => { let f = self.func(false)?; self.def.funcs.push(f) }
            "memo" => { if !self.eat_id("fn") { return self.wrong("`fn`") } let f = self.func(true)?; self.def.funcs.push(f) }
            "record" => {
                let n = self.upper("a name")?;
                self.expect("{")?;
                let mut v = vec![];
                while !self.eat("}") { let f = self.ident("a field")?; self.expect(":")?; let ty = self.ty()?; let d = if self.eat("=") { Some(self.expr()?) } else { None }; v.push(Param { name: f, ty, default: d }); self.eat(","); }
                self.def.records.push((n, v));
            }
            "enum" => {
                let n = self.upper("a name")?;
                self.expect("{")?;
                let mut v = vec![];
                while !self.eat("}") { let f = self.upper("a variant")?; let ps = if self.is("(") { self.params()? } else { vec![] }; v.push((f, ps)); self.eat(","); }
                self.def.enums.push((n, v));
            }
            "check" | "pass" => {
                let fst = self.peek().start;
                let name = self.small("a name")?;
                let params = self.params()?;
                if params.len() != 1 { return err(format!("a {word} has one parameter: the kind of node it looks at"), self.span(st)) }
                self.expect("{")?;
                let (stage, level, code) = self.hook_settings()?;
                let mut v = vec![];
                while !self.eat("}") { v.push(self.stmt()?); self.eat(";"); }
                let body = self.ex(ExK::Block(v), fst);
                let h = Hook { func: Func { name, params, result: None, body, memo: false, span: self.span(st) }, stage, level, code };
                if &*word == "check" { self.def.checks.push(h) } else { self.def.passes.push(h) }
            }
            "analysis" => {
                let name = self.small("a name")?;
                let param = self.params()?.first().map(|p| p.name.clone()).unwrap_or("f".into());
                self.expect("{")?;
                let u = self.ex(ExK::Unit, st);
                let mut a = Analysis { name, param, forward: true, start: u.clone(), join: u, at: vec![], span: Span::default() };
                while !self.eat("}") {
                    let t = self.peek();
                    match &*self.ident("`direction`, `start`, `join` or `at`")? {
                        "direction" => { self.expect(":")?; a.forward = &*self.ident("`forward` or `backward`")? == "forward" }
                        "start" => { self.expect(":")?; a.start = self.expr()? }
                        "join" => { self.expect(":")?; a.join = self.expr()? }
                        "calls" => return self.not_yet("analyses across functions", &t),
                        "at" => { let p = self.hpat()?; self.expect("=>")?; let e = self.expr()?; a.at.push((p, e)) }
                        w => { let m = format!("an analysis has no part `{w}`"); return err(m, self.sp(&t)) }
                    }
                }
                a.span = self.span(st);
                self.def.analyses.push(a);
            }
            "optimize" => {
                let name = self.small("a name")?;
                self.expect("{")?;
                let mut o = Optimize { name, stage: "middle".into(), level: 1, strategy: "simplify".into(), rules: vec![], costs: vec![], span: self.span(st) };
                while !self.eat("}") {
                    let t = self.peek();
                    if let T::Id(w) = &t.t && self.peek2().t == T::Sym(":") {
                        self.next(); self.next();
                        match &**w {
                            "stage" => o.stage = self.ident("a stage")?,
                            "strategy" => o.strategy = self.ident("a strategy")?,
                            "level" | "limit" => { let T::Num(n) = self.next().t else { return self.wrong("a number") }; if &**w == "level" { o.level = n as u32 } }
                            _ => { let m = format!("`{w}` is not a setting of `optimize`"); return err(m, self.sp(&t)) }
                        }
                        continue;
                    }
                    if self.is_id("cost") && matches!(self.peek2().t, T::Quote) { self.next(); let p = self.hpat()?; self.expect("=")?; let e = self.expr()?; o.costs.push((p, e)); continue }
                    let from = self.hpat()?;
                    let both = self.is("<=>");
                    if both { let t = self.next(); if &*o.strategy != "search" { return err("`<=>` needs `strategy: search`, because the rules would undo each other forever", self.sp(&t)) } } else { self.expect("=>")?; }
                    let to = self.expr()?;
                    let when = if self.eat_id("when") { Some(self.guard()?) } else { None };
                    o.rules.push(Rewrite { from, to, when, span: self.span(t.start) });
                }
                if &*o.strategy == "search" { return self.not_yet("`strategy: search`", &t) }
                self.def.optimizes.push(o);
            }
            "types" => self.types()?,
            "library" => self.library()?,
            "test" => self.test(st)?,
            "explain" => { let c = self.plain()?; let x = self.plain()?; self.def.explains.push((c, x.to_string())) }
            "option" => {
                let n = self.small("a name")?;
                self.expect(":")?;
                let ty = if self.peek().t == T::Str { while self.peek().t == T::Str { self.plain()?; self.eat("|"); } TyEx { name: "text".into(), args: vec![], span: self.span(st) } } else { self.ty()? };
                self.expect("=")?;
                let v = self.expr()?;
                let about = if self.peek().t == T::Str { self.plain()?.to_string() } else { String::new() };
                self.def.options.push((n, ty, v, about));
            }
            "names" | "behavior" | "layout" | "modules" | "checks" | "target" | "diagnostics" => {
                let v = self.settings()?;
                self.def.settings.entry(word.to_string()).or_default().extend(v);
            }
            "messages" | "editor" | "format" | "pipeline" => { self.unused(&format!("the `{word}` block"), &t); if self.peek().t == T::Str { self.plain()?; } else if matches!(self.peek().t, T::Id(_)) { self.next(); } self.skip_block()? }
            "macros" | "preprocess" | "preprocessor" | "typeform" => return self.not_yet(&format!("`{word}`"), &t),
            _ => {
                let words = ["language", "use", "token", "skip", "reserve", "recover", "tight", "rule", "extend", "replace", "remove", "construct", "fn", "memo", "record", "enum", "check", "pass", "analysis", "optimize", "types", "library", "test", "explain", "option", "names", "behavior", "layout", "modules", "checks", "target", "diagnostics", "messages", "editor", "format", "pipeline"];
                let mut d = Diag::error(format!("`{word}` does not start a declaration"), self.sp(&t));
                if let Some(s) = similar(&word, words.into_iter()).first() { d = d.help(format!("did you mean `{s}`?")) }
                return Err(Box::new(d));
            }
        }
        Ok(())
    }
}

/// Reads helper code from the inside of a quote.
pub fn expression(text: &str, span: Span) -> Res<Ex> {
    // keep positions right by reading the code at its place in the file
    let whole = file(span.file).text.clone();
    let src = if whole.get(span.start as usize..span.start as usize + text.len()) == Some(text) { format!("{}{text}", " ".repeat(span.start as usize)) } else { text.to_string() };
    let (mut def, mut quotes, mut notes) = (Def::default(), (1 << 40) + ((crate::meaning::value::fresh_id() as usize) << 8), vec![]);
    let mut r = Reader { src: &src, file: span.file, pos: 0, peeked: None, def: &mut def, dir: PathBuf::new(), no_lambda: false, quotes: &mut quotes, notes: &mut notes, load: &|_| None };
    r.expr()
}
