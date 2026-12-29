//! Reads programs in the user's language.
//!
//! The parser follows the grammar from the top and keeps every reading that is still possible,
//! so grammars may be ambiguous and may be recursive on the left. Results are remembered per
//! rule and position, which keeps the work small for ordinary grammars.
use crate::definition::ast::*;
use crate::diag::*;
use crate::syntax::grammar::*;
use crate::meaning::value::*;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Marks the start and end of a `$hole` in a quote.
pub const HOLE: char = '\u{E001}';
pub const HOLE_END: char = '\u{E002}';

pub struct Cond<'a> { pub labels: Vec<(S, Val)>, pub inside: &'a [S], pub same_line: bool, pub line_start: bool, pub types: &'a [S], pub span: Span }
/// What the parser needs from the rest of the compiler: running helper code.
pub trait Host {
    fn cond(&self, e: &Ex, c: &Cond) -> Res<bool>;
    fn scan(&self, f: &S, text: &str, at: usize, file: u32) -> Res<Option<usize>>;
    fn convert(&self, f: &S, text: &str, span: Span) -> Res<Val>;
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
struct Ctx { without: Vec<S>, indent: i32, item: usize, inside: Vec<S> }

type Caps = Option<Rc<Cap>>;
struct Cap { label: S, val: Pv, prev: Caps }
/// A value while parsing. Lists are shared chains until they are needed.
#[derive(Clone)]
enum Pv { V(Val), L(Chain) }
#[derive(Clone)]
struct Chain(Option<Rc<(Val, Chain)>>);
impl Pv {
    fn get(&self) -> Val {
        match self {
            Pv::V(v) => v.clone(),
            Pv::L(c) => { let mut v = vec![]; let mut c = &c.0; while let Some(x) = c { v.push(x.0.clone()); c = &x.1.0 } v.reverse(); Val::list(v) }
        }
    }
}

#[derive(Clone)]
struct Path { pos: usize, caps: Caps, val: Pv, ctx: u32, saved: Saved, join: bool, barrier: bool, from_rule: bool, last: usize, right: u16 }
/// The contexts outside of the brackets that are open.
#[derive(Clone)]
struct Saved(Option<Rc<(u32, Saved)>>);

#[derive(Clone)]
struct Found { end: usize, node: N, level: u16, right: u16, last: usize }
type Key = (u32, u32, usize, u16, u32);
type Marks = Option<Rc<(S, usize, usize, Mk)>>;
#[derive(Clone)]
struct Mk(Marks);

pub struct Parser<'a> {
    g: &'a Grammar,
    host: &'a dyn Host,
    text: Rc<str>,
    file: u32,
    ctxs: Vec<Ctx>,
    ctx_ids: HashMap<Ctx, u32>,
    memo: HashMap<Key, Rc<Vec<Found>>>,
    log: Vec<Key>,
    active: HashMap<Key, (Rc<Vec<Found>>, bool)>,
    skips: HashMap<usize, usize>,
    toks: HashMap<(usize, usize), Option<(usize, Val)>>,
    /// Line breaks that do not end anything.
    joined: HashSet<usize>,
    far: usize,
    expected: Vec<String>,
    custom: Option<(usize, String)>,
    starts: Vec<usize>,
    types: Vec<S>,
    clashes: HashMap<u32, (String, String)>,
    fatal: Option<Box<Diag>>,
    bol: Vec<usize>,
    recover: Vec<S>,
}

pub struct Parsed { pub tree: Option<N>, pub errors: Vec<Diag>, pub warnings: Vec<Diag> }

fn cat(p: &mut Vec<Path>, new: Path) { if !p.iter().any(|x| x.pos == new.pos && x.ctx == new.ctx && x.join == new.join) { p.push(new) } }

impl<'a> Parser<'a> {
    pub fn new(g: &'a Grammar, host: &'a dyn Host, text: &str, file: u32, recover: &[S]) -> Parser<'a> {
        let mut p = Parser { g, host, text: text.into(), file, ctxs: vec![], ctx_ids: HashMap::new(), memo: HashMap::new(), log: vec![], active: HashMap::new(), skips: HashMap::new(), toks: HashMap::new(), joined: HashSet::new(), far: 0, expected: vec![], custom: None, starts: vec![], types: vec![], clashes: HashMap::new(), fatal: None, bol: vec![], recover: recover.to_vec() };
        p.prepare();
        p
    }
    fn prepare(&mut self) {
        self.memo.clear(); self.log.clear(); self.skips.clear(); self.toks.clear(); self.joined.clear(); self.active.clear();
        self.far = 0; self.expected.clear(); self.custom = None; self.starts.clear(); self.types.clear();
        self.bol = std::iter::once(0).chain(self.text.match_indices('\n').map(|m| m.0 + 1)).collect();
        if matches!(self.g.style, Style::Lines | Style::Indent) { self.find_joined() }
    }
    fn ctx(&mut self, c: Ctx) -> u32 {
        if let Some(i) = self.ctx_ids.get(&c) { return *i }
        let i = self.ctxs.len() as u32;
        self.ctxs.push(c.clone());
        self.ctx_ids.insert(c, i);
        i
    }
    fn span(&self, a: usize, b: usize) -> Span { Span::new(self.file, a, b) }
    fn at(&self, p: usize) -> Option<char> { self.text[p..].chars().next() }

    // ----- lines -----

    fn col(&self, p: usize) -> i32 {
        let i = self.bol.partition_point(|b| *b <= p) - 1;
        self.text[self.bol[i]..p].chars().map(|c| if c == '\t' { 8 } else { 1 }).sum()
    }
    fn first_on_line(&self, p: usize) -> bool {
        let i = self.bol.partition_point(|b| *b <= p) - 1;
        self.text[self.bol[i]..p].chars().all(|c| c == ' ' || c == '\t')
    }
    /// Finds the line breaks that are inside brackets, after an operator, and so on.
    fn find_joined(&mut self) {
        let g = self.g;
        let mut open: Vec<char> = vec![];
        let mut p = 0;
        let mut last = 0; // the end of the last word that is not a comment
        let mut start = true;
        while let Some(c) = self.at(p) {
            if c == '\n' {
                let text = self.text.clone();
                let before = text[..last].trim_end();
                let next = self.skip_all(p);
                let after = &text[next..];
                let longest = |v: &[S], f: &dyn Fn(&str) -> bool| v.iter().filter(|s| f(s)).map(|s| s.len()).max().unwrap_or(0);
                let lines = g.style == Style::Lines;
                let in_brackets = open.last().is_some_and(|c| g.ignore_inside.contains(c)) || open.iter().any(|c| g.ignore_inside.contains(c) && *c != '{') && open.last() != Some(&'{');
                let ends = |v: &[S]| longest(v, &|s| before.ends_with(s) && (!is_word(s) || !before[..before.len() - s.len()].ends_with(|c: char| c.is_alphanumeric())));
                let bin = ends(&g.infix).max(ends(&g.prefix.iter().filter(|p| !is_word(p)).cloned().collect::<Vec<_>>()));
                let after_op = lines && !start && (before.ends_with([',', '(', '[', '{']) || (bin > 0 && bin > ends(&g.postfix)));
                let before_op = lines && match &g.continue_before { Some(v) => v.iter().any(|s| after.starts_with(&**s)), None => { let l = longest(&g.infix, &|s| !is_word(s) && after.starts_with(s)); l > 0 && l >= longest(&g.prefix, &|s| after.starts_with(s)) } };
                if in_brackets || after_op || before_op { self.joined.insert(p); }
                p += 1;
                continue;
            }
            if g.continue_with.as_ref().is_some_and(|w| self.text[p..].starts_with(&**w) && self.text[p + w.len()..].starts_with('\n')) {
                let w = g.continue_with.as_ref().unwrap().len();
                self.joined.insert(p + w);
                p += w + 1;
                continue;
            }
            if let Some(e) = self.skip_one(p) { p = e; continue }
            if c == '"' || c == '\'' || c == '`' {
                let best = (0..g.tokens.len()).filter(|i| !g.wordlike.contains(i)).filter_map(|i| self.token(i, p)).map(|t| t.0).max();
                if let Some(e) = best { p = e; last = p; start = false; continue }
            }
            if matches!(c, '(' | '[' | '{') { open.push(c) }
            if matches!(c, ')' | ']' | '}') { open.pop(); }
            p += c.len_utf8();
            last = p;
            start = false;
        }
        self.toks.clear();
    }

    // ----- space and comments -----

    /// One comment or blank at `p`, never a line break.
    fn skip_one(&mut self, p: usize) -> Option<usize> {
        let g = self.g;
        let text = self.text.clone();
        let rest = &text[p..];
        if g.skips.is_empty() || (g.skips.len() == 1 && matches!(g.skips[0], Skip::Doc(_))) {
            let c = rest.chars().next()?;
            if c != '\n' && c.is_whitespace() { return Some(p + c.len_utf8()) }
            if rest.starts_with("//") { return Some(p + rest.find('\n').unwrap_or(rest.len())) }
            if rest.starts_with("/*") { return rest.find("*/").map(|i| p + i + 2) }
        }
        for s in &g.skips {
            match s {
                Skip::Pat(q) | Skip::Doc(q) => if !rest.starts_with('\n') && let Some(e) = self.chars(q, p) && e > p { return Some(e) },
                Skip::Nested(a, b) => if rest.starts_with(&**a) {
                    let (mut d, mut q) = (0, p);
                    loop {
                        let r = &self.text[q..];
                        if r.starts_with(&**a) { d += 1; q += a.len() } else if r.starts_with(&**b) { d -= 1; q += b.len(); if d == 0 { return Some(q) } } else { q += r.chars().next()?.len_utf8() }
                    }
                },
            }
        }
        None
    }
    fn skips_newline(&self) -> bool {
        self.g.style != Style::Free || self.g.skips.is_empty() || self.g.skips.iter().any(|s| match s { Skip::Pat(p) => self.newline_pat(p), Skip::Nested(..) => false, Skip::Doc(_) => false }) || self.g.skips.iter().all(|s| matches!(s, Skip::Doc(_)))
    }
    fn newline_pat(&self, p: &Pat) -> bool { match &p.k { PatK::Word(w) => &**w == "newline" || &**w == "any", PatK::Alt(v) => v.iter().any(|x| self.newline_pat(x)), PatK::Except(a, _) | PatK::Star(a) | PatK::Plus(a) => self.newline_pat(a), PatK::Lit { text, .. } => &**text == "\n", _ => false } }
    fn skip_all(&mut self, mut p: usize) -> usize {
        loop { if self.text[p..].starts_with('\n') { p += 1 } else if let Some(e) = self.skip_one(p) { p = e } else { return p } }
    }
    /// Skips what the language ignores, up to a line break that counts.
    fn skip(&mut self, from: usize) -> usize {
        if let Some(e) = self.skips.get(&from) { return *e }
        let lines = matches!(self.g.style, Style::Lines | Style::Indent);
        let nl = self.skips_newline();
        let mut p = from;
        loop {
            if self.text[p..].starts_with('\n') { if nl && (!lines || self.joined.contains(&p)) { p += 1 } else { break } }
            else if lines && let Some(w) = &self.g.continue_with && self.text[p..].starts_with(&**w) && self.joined.contains(&(p + w.len())) { p += w.len() + 1 }
            else if let Some(e) = self.skip_one(p) { p = e } else { break }
        }
        self.skips.insert(from, p);
        p
    }

    // ----- tokens -----

    fn chars(&mut self, p: &Pat, at: usize) -> Option<usize> { self.ch(p, at, &Mk(None)).into_iter().map(|e| e.0).max() }
    fn ch(&mut self, p: &Pat, at: usize, m: &Mk) -> Vec<(usize, Mk)> {
        let c = self.at(at);
        let one = |y: bool| if y { vec![(at + c.map_or(0, |c| c.len_utf8()), m.clone())] } else { vec![] };
        match &p.k {
            PatK::Lit { text, .. } => if self.text[at..].starts_with(&**text) { vec![(at + text.len(), m.clone())] } else { vec![] },
            PatK::Range(a, b) => one(c.is_some_and(|c| c >= *a && c <= *b)),
            PatK::Word(w) => one(c.is_some_and(|c| match &**w {
                "digit" => c.is_ascii_digit(), "hex_digit" => c.is_ascii_hexdigit(), "octal_digit" => ('0'..='7').contains(&c), "binary_digit" => c == '0' || c == '1',
                "letter" => c.is_alphabetic(), "upper" => c.is_uppercase(), "lower" => c.is_lowercase(),
                "ident_start" => unicode_ident::is_xid_start(c), "ident_continue" => unicode_ident::is_xid_continue(c),
                "space" => c.is_whitespace() && c != '\n', "newline" => c == '\n', "any" => true, _ => false,
            })),
            PatK::Seq(v) => { let mut s = vec![(at, m.clone())]; for x in v { let mut n: Vec<(usize, Mk)> = vec![]; for (e, m) in &s { for r in self.ch(x, *e, m) { if !n.iter().any(|y| y.0 == r.0) { n.push(r) } } } s = n } s }
            PatK::Alt(v) => { let mut n: Vec<(usize, Mk)> = vec![]; for x in v { for r in self.ch(x, at, m) { if !n.iter().any(|y| y.0 == r.0) { n.push(r) } } } n }
            PatK::Opt(x) => { let mut n = self.ch(x, at, m); if !n.iter().any(|y| y.0 == at) { n.push((at, m.clone())) } n }
            PatK::Star(x) | PatK::Plus(x) => {
                let mut all = if matches!(p.k, PatK::Star(_)) { vec![(at, m.clone())] } else { vec![] };
                let mut front = vec![(at, m.clone())];
                while let Some((e, m)) = front.pop() { for r in self.ch(x, e, &m) { if r.0 > e && !all.iter().rev().take(8).any(|y| y.0 == r.0) { all.push(r.clone()); front.push(r) } } }
                all
            }
            PatK::List { item, sep, min, .. } => {
                let mut all = if *min == 0 { vec![(at, m.clone())] } else { vec![] };
                let mut front = self.ch(item, at, m);
                while let Some((e, m)) = front.pop() { all.push((e, m.clone())); for (f, m) in self.ch(sep, e, &m) { front.extend(self.ch(item, f, &m)) } }
                all
            }
            PatK::Label(n, x) => self.ch(x, at, m).into_iter().map(|(e, k)| (e, Mk(Some(Rc::new((n.clone(), at, e, k)))))).collect(),
            PatK::And(x) => if self.ch(x, at, m).is_empty() { vec![] } else { vec![(at, m.clone())] },
            PatK::Not(x) => if self.ch(x, at, m).is_empty() { vec![(at, m.clone())] } else { vec![] },
            PatK::Except(a, b) => if self.ch(b, at, m).is_empty() { self.ch(a, at, m) } else { vec![] },
            PatK::Else(x, _) | PatK::Without(x, _) => self.ch(x, at, m),
            PatK::Joined => vec![(at, m.clone())],
            PatK::Ref { name, .. } => match self.g.token_index.get(name) {
                Some(t) => match self.g.tokens[*t].pat.clone() { Some(q) => self.ch(&q, at, m), None => self.token(*t, at).map(|t| (t.0, m.clone())).into_iter().collect() },
                None => vec![],
            },
            PatK::Call(w, a) => match &**w {
                "until" => {
                    let mut p = at;
                    loop {
                        if !self.ch(&a[0], p, m).is_empty() { return vec![(p, m.clone())] }
                        match self.at(p) { Some(c) => p += c.len_utf8(), None => return if matches!(&a[0].k, PatK::Word(w) if &**w == "newline") { vec![(p, m.clone())] } else { vec![] } }
                    }
                }
                "same" => {
                    let PatK::Word(l) = &a[0].k else { return vec![] };
                    let mut k = &m.0;
                    while let Some(x) = k { if x.0 == *l { let t = self.text[x.1..x.2].to_string(); return if self.text[at..].starts_with(&t) { vec![(at + t.len(), m.clone())] } else { vec![] } } k = &x.3.0 }
                    vec![]
                }
                _ => vec![],
            },
        }
    }
    fn unescape(&self, s: &str) -> String {
        let mut o = String::new();
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            if c != '\\' { o.push(c); continue }
            match it.next() {
                Some('n') => o.push('\n'), Some('t') => o.push('\t'), Some('r') => o.push('\r'), Some('0') => o.push('\0'), Some('a') => o.push('\x07'), Some('b') => o.push('\x08'), Some('f') => o.push('\x0c'), Some('v') => o.push('\x0b'),
                Some('x') => { let h: String = it.by_ref().take(2).collect(); o.push(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}')) }
                Some('u') => {
                    let h: String = if it.peek() == Some(&'{') { it.next(); it.by_ref().take_while(|c| *c != '}').collect() } else { it.by_ref().take(4).collect() };
                    o.push(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'))
                }
                Some('\n') => {}
                Some(c) => o.push(c),
                None => {}
            }
        }
        o
    }
    fn quoted(&self, p: usize, q: char) -> Option<usize> {
        let mut it = self.text[p..].char_indices();
        if it.next()?.1 != q { return None }
        while let Some((i, c)) = it.next() { match c { '\\' => { it.next(); } '\n' => return None, c if c == q => return Some(p + i + 1), _ => {} } }
        None
    }
    /// Tries one kind of token at `p`; gives its end and value.
    fn token(&mut self, t: usize, p: usize) -> Option<(usize, Val)> {
        if let Some(r) = self.toks.get(&(t, p)) { return r.clone() }
        let r = self.token_new(t, p);
        self.toks.insert((t, p), r.clone());
        r
    }
    fn token_new(&mut self, t: usize, p: usize) -> Option<(usize, Val)> {
        use unicode_normalization::UnicodeNormalization;
        let def = &self.g.tokens[t];
        let name_val = |s: &Self, e: usize| Val::Name(Name::new(&s.text[p..e].nfc().collect::<String>(), s.span(p, e)));
        let is_reserved = |s: &Self, e: usize| { let w = &s.text[p..e]; if s.g.any_case { s.g.reserved.contains(&*w.to_lowercase()) } else { s.g.reserved.contains(w) } };
        if let Some(f) = &def.scan {
            return match self.host.scan(f, &self.text, p, self.file) { Ok(e) => e.map(|e| (e, name_val(self, e))), Err(d) => { self.fatal.get_or_insert(d); None } };
        }
        let Some(pat) = &def.pat else {
            let b = self.text.as_bytes();
            let digits = |mut e: usize| { while b.get(e).is_some_and(|c| c.is_ascii_digit() || (*c == b'_' && e > p)) { e += 1 } e };
            return match &*def.name {
                "Name" => {
                    let c = self.at(p)?;
                    if !(unicode_ident::is_xid_start(c) || c == '_') { return None }
                    let e = self.text[p..].char_indices().find(|(_, c)| !unicode_ident::is_xid_continue(*c)).map_or(self.text.len(), |x| p + x.0);
                    (!is_reserved(self, e)).then(|| (e, name_val(self, e)))
                }
                "Integer" => {
                    let r = &self.text[p..];
                    for (pre, base) in [("0x", 16), ("0b", 2), ("0o", 8)] {
                        if r.starts_with(pre) {
                            let n = r[2..].find(|c: char| !(c.is_digit(base) || c == '_')).unwrap_or(r.len() - 2);
                            if n > 0 { return Some((p + 2 + n, Val::Int(i128::from_str_radix(&r[2..2 + n].replace('_', ""), base).ok()?))) }
                        }
                    }
                    let e = digits(p);
                    if e == p { return None }
                    if self.g.uses_decimal && let Some(d) = self.g.token_index.get("Decimal") && self.token(*d, p).is_some_and(|d| d.0 > e) { return None }
                    Some((e, Val::Int(self.text[p..e].replace('_', "").parse().unwrap_or(i128::MAX))))
                }
                "Decimal" => {
                    let mut e = digits(p);
                    if e == p { return None }
                    let mut frac = false;
                    if b.get(e) == Some(&b'.') && b.get(e + 1).is_some_and(|c| c.is_ascii_digit()) { e = digits(e + 1); frac = true }
                    if matches!(b.get(e), Some(b'e' | b'E')) {
                        let q = if matches!(b.get(e + 1), Some(b'+' | b'-')) { e + 2 } else { e + 1 };
                        if b.get(q).is_some_and(|c| c.is_ascii_digit()) { e = digits(q); frac = true }
                    }
                    frac.then(|| (e, Val::Float(self.text[p..e].replace('_', "").parse().unwrap_or(0.0))))
                }
                "String" => { let e = self.quoted(p, '"')?; Some((e, Val::Text(self.unescape(&self.text[p + 1..e - 1]).as_str().into()))) }
                "Char" => { let e = self.quoted(p, '\'')?; let s = self.unescape(&self.text[p + 1..e - 1]); (s.chars().count() == 1).then(|| (e, Val::Text(s.as_str().into()))) }
                _ => None,
            };
        };
        let pat = pat.clone();
        let (e, marks) = self.ch(&pat, p, &Mk(None)).into_iter().max_by_key(|e| e.0)?;
        if e == p { return None }
        let part = |s: &Self, l: &Option<S>| -> String {
            let Some(l) = l else { return s.text[p..e].into() };
            let (mut a, mut b) = (usize::MAX, 0);
            let mut k = &marks.0;
            while let Some(x) = k { if x.0 == *l { a = a.min(x.1); b = b.max(x.2) } k = &x.3.0 }
            if a > b { String::new() } else { s.text[a..b].into() }
        };
        let text = |s: &Self, l: &Option<S>, esc: &Option<S>| { let t = part(s, l); if esc.is_some() { s.unescape(&t) } else { t } };
        let v = match &def.conv {
            Conv::None => { if is_reserved(self, e) { return None } name_val(self, e) }
            Conv::Int(l, b) => { let s = part(self, l).replace('_', ""); match i128::from_str_radix(&s, *b) { Ok(n) => Val::Int(n), Err(_) => return None } }
            Conv::Float(l) => Val::Float(part(self, l).replace('_', "").parse().ok()?),
            Conv::Text(l, x) | Conv::Char(l, x) => Val::Text(text(self, l, x).as_str().into()),
            Conv::Func(f) => match self.host.convert(f, &self.text[p..e], self.span(p, e)) { Ok(v) => v, Err(d) => { self.fatal.get_or_insert(d); return None } },
        };
        Some((e, v))
    }
    fn lit(&mut self, l: &Lit, p: usize) -> Option<usize> {
        let r = &self.text[p..];
        let ok = if self.g.any_case && l.word { r.get(..l.text.len()).is_some_and(|x| x.eq_ignore_ascii_case(&l.text)) } else { r.starts_with(&*l.text) };
        if !ok { return None }
        let e = p + l.text.len();
        if l.word {
            if self.at(e).is_some_and(unicode_ident::is_xid_continue) && l.text.ends_with(unicode_ident::is_xid_continue) { return None }
            for t in &self.g.wordlike { if self.token(*t, p).is_some_and(|t| t.0 > e) { return None } }
        }
        Some(e)
    }

    // ----- failures -----

    fn fail(&mut self, p: usize, what: String) {
        if p > self.far { self.far = p; self.expected.clear() }
        if p == self.far && !self.expected.contains(&what) { self.expected.push(what) }
    }
    /// Whether a word may stand at `p`, given the indentation of the current block.
    fn allowed(&mut self, p: usize, ctx: u32) -> bool {
        let c = &self.ctxs[ctx as usize];
        match self.g.style {
            Style::Indent => p >= self.text.len() || !self.first_on_line(p) || self.col(p) == c.indent || p > 0 && self.joined.contains(&(self.text[..p].rfind('\n').unwrap_or(usize::MAX))),
            Style::Offside => c.indent < 0 || p == c.item || p >= self.text.len() || !self.first_on_line(p) || self.col(p) > c.indent,
            _ => true,
        }
    }

    // ----- patterns -----

    fn hole(&mut self, p: usize) -> Option<(usize, N)> {
        if self.at(p) != Some(HOLE) { return None }
        let e = p + self.text[p..].find(HOLE_END)?;
        let s = &self.text[p + HOLE.len_utf8()..e];
        let (name, spread) = match s.strip_suffix("...") { Some(n) => (n.trim_end_matches(','), true), None => (s, false) };
        let node = Rc::new(Node { kind: "$".into(), core: false, parts: vec![("name".into(), Val::text(name)), ("spread".into(), Val::Bool(spread))], span: self.span(p, e), id: fresh_id(), from: (0, From::Hole), syntax: None });
        Some((e + HOLE_END.len_utf8(), node))
    }

    fn run(&mut self, g: &'a G, p: Path, tight: bool) -> Vec<Path> {
        let after_rule_lit = p.from_rule && matches!(g, G::Lit(_));
        match g {
            G::Seq(v) => {
                let mut front = vec![p];
                let single = v.iter().filter(|x| !matches!(x, G::Lit(_) | G::Joined | G::And(_) | G::Not(_) | G::End | G::Newline)).count() == 1;
                for x in v {
                    let mut n = vec![];
                    for q in front {
                        let keep = (single && matches!(x, G::Lit(_) | G::Joined | G::And(_) | G::Not(_) | G::End | G::Newline)).then(|| q.val.clone());
                        for mut r in self.run(x, q, tight) { if let Some(k) = &keep { r.val = k.clone() } cat(&mut n, r) }
                    }
                    if n.is_empty() { return n }
                    front = n;
                }
                if !single && v.len() != 1 { for q in &mut front { q.val = Pv::V(Val::Unit) } }
                front
            }
            G::Alt(v) => {
                let mut n: Vec<Path> = vec![];
                for x in v { for r in self.run(x, p.clone(), tight) { cat(&mut n, r) } }
                n.sort_by_key(|x| std::cmp::Reverse(x.pos));
                n
            }
            G::Opt(x) => {
                let mut n: Vec<Path> = vec![];
                for r in self.run(x, p.clone(), tight) { cat(&mut n, r) }
                cat(&mut n, Path { val: Pv::V(Val::None), ..p });
                n
            }
            G::Star(x, min) => {
                let mut stops: Vec<Path> = vec![];
                let mut front = vec![Path { val: Pv::L(Chain(None)), ..p }];
                let mut count = 0;
                while !front.is_empty() {
                    if count >= *min { for f in &front { cat(&mut stops, f.clone()) } }
                    let mut n = vec![];
                    for f in front {
                        let Pv::L(chain) = f.val.clone() else { unreachable!() };
                        let from = f.pos;
                        let s = if tight { from } else { self.skip(from) };
                        if self.starts.last() != Some(&s) { self.starts.push(s) }
                        for mut r in self.run(x, Path { val: Pv::V(Val::Unit), ..f }, tight) {
                            if r.pos <= from { continue }
                            r.val = Pv::L(Chain(Some(Rc::new((r.val.get(), chain.clone())))));
                            if !stops.iter().any(|s| s.pos == r.pos && s.ctx == r.ctx) { cat(&mut n, r) }
                        }
                    }
                    front = n;
                    count += 1;
                }
                stops.sort_by_key(|x| std::cmp::Reverse(x.pos));
                stops
            }
            G::List { item, sep, min, trailing } => {
                let mut stops: Vec<Path> = vec![];
                if *min == 0 { stops.push(Path { val: Pv::L(Chain(None)), ..p.clone() }) }
                let mut front = vec![Path { val: Pv::L(Chain(None)), ..p }];
                let mut count = 0;
                while !front.is_empty() {
                    let mut n = vec![];
                    for f in front {
                        let Pv::L(chain) = f.val.clone() else { unreachable!() };
                        for mut r in self.run(item, Path { val: Pv::V(Val::Unit), ..f }, tight) { r.val = Pv::L(Chain(Some(Rc::new((r.val.get(), chain.clone()))))); cat(&mut n, r) }
                    }
                    count += 1;
                    front = vec![];
                    for f in n {
                        let l = f.val.clone();
                        for mut r in self.run(sep, f.clone(), tight) { 
                            r.val = l.clone();
                            if count >= *min && *trailing != Trailing::Forbid { cat(&mut stops, r.clone()) }
                            if !front.iter().any(|x: &Path| x.pos == r.pos) { front.push(r) }
                        }
                        if count >= *min && *trailing != Trailing::Require { cat(&mut stops, f) }
                    }
                }
                stops.sort_by_key(|x| std::cmp::Reverse(x.pos));
                stops
            }
            G::Label(n, x) => {
                let mut v = self.run(x, p, tight);
                for r in &mut v { r.caps = Some(Rc::new(Cap { label: n.clone(), val: r.val.clone(), prev: r.caps.take() })) }
                v
            }
            G::And(x) => if self.quiet(|s| s.run(x, p.clone(), tight).is_empty()) { vec![] } else { vec![p] },
            G::Not(x) => if self.quiet(|s| s.run(x, p.clone(), tight).is_empty()) { vec![p] } else { vec![] },
            G::Joined => vec![Path { join: true, ..p }],
            G::Without(x, w) => {
                let old = p.ctx;
                let mut c = self.ctxs[old as usize].clone();
                c.without.extend(w.iter().cloned()); c.without.sort(); c.without.dedup();
                let ctx = self.ctx(c);
                let mut v = self.run(x, Path { ctx, ..p }, tight);
                for r in &mut v { r.ctx = old }
                v
            }
            G::Else(x, m) => {
                let q = if tight { p.pos } else { self.skip(p.pos) };
                let v = self.run(x, p, tight);
                if v.is_empty() && self.far == q && self.custom.as_ref().is_none_or(|c| c.0 < q) {
                    let t = match &*m.k { ExK::Str(v) => v.iter().map(|p| match p { Piece::Text(t) => t.to_string(), Piece::Code(c) => text_of(c.span) }).collect::<String>(), _ => String::new() };
                    self.custom = Some((q, t));
                }
                v
            }
            _ => {
                let q = if tight && !after_rule_lit { p.pos } else { self.skip(p.pos) };
                if p.join && q != p.pos { return vec![] }
                let broken = q > p.pos && self.text[p.pos..q].contains('\n');
                let next = |pos: usize, val: Val| Path { pos, val: Pv::V(val), join: false, barrier: false, from_rule: false, last: q, right: CLOSED, ..p.clone() };
                match g {
                    G::End => match self.end(q) { Some(e) => vec![next(e, Val::Unit)], None => { self.fail(q, "the end of the line".into()); vec![] } },
                    G::Newline => if self.text[q..].starts_with('\n') { vec![next(q + 1, Val::Unit)] } else { self.fail(q, "a new line".into()); vec![] },
                    G::Lit(l) => {
                        let mut v = vec![];
                        if (!p.barrier || !broken || &*l.text == ";") && self.allowed(q, p.ctx) && let Some(e) = self.lit(l, q) {
                            let mut r = next(e, Val::Name(Name::new(&self.text[q..e], self.span(q, e))));
                            r.barrier = self.g.never_split.contains(&l.text);
                            // inside brackets, `without` does not count
                            if matches!(&*l.text, "(" | "[" | "{") {
                                let mut c = self.ctxs[p.ctx as usize].clone();
                                r.saved = Saved(Some(Rc::new((p.ctx, p.saved.clone()))));
                                if !c.without.is_empty() { c.without.clear(); r.ctx = self.ctx(c) }
                            } else if matches!(&*l.text, ")" | "]" | "}") && let Some(s) = &p.saved.0 { r.ctx = s.0; r.saved = s.1.clone() }
                            v.push(r);
                        } else if self.g.style == Style::Semicolons && &*l.text == ";" && (broken || q >= self.text.len() || self.text[q..].starts_with('}')) {
                            v.push(next(p.pos, Val::Unit));
                        } else { self.fail(q, format!("`{}`", l.text)) }
                        v
                    }
                    G::Tok(t) => {
                        if p.barrier && broken { return vec![] }
                        if let Some((e, n)) = self.hole(q) { return vec![next(e, Val::Node(Rc::new(Node { kind: "$tok".into(), core: false, parts: n.parts.clone(), span: n.span, id: n.id, from: n.from, syntax: None })))] }
                        if self.allowed(q, p.ctx) && let Some((e, v)) = self.token(*t, q) { return vec![next(e, v)] }
                        let what = self.g.tokens[*t].name.clone();
                        let r = self.g.tokens[*t].pat.is_none().then(|| match &*what { "Name" => "a name".into(), "Integer" => "a whole number".into(), "Decimal" => "a number".into(), "String" => "a text".into(), _ => "a character".to_string() });
                        self.fail(q, r.unwrap_or_else(|| format!("a {}", what.to_lowercase())));
                        vec![]
                    }
                    G::Chars(c) => match if self.allowed(q, p.ctx) { self.chars(c, q) } else { None } { Some(e) => vec![next(e, Val::Name(Name::new(&self.text[q..e], self.span(q, e))))], None => { self.fail(q, "something else".into()); vec![] } },
                    G::Balanced => {
                        let (mut e, mut open) = (q, vec![]);
                        while let Some(c) = self.at(e) {
                            match c { '(' | '[' | '{' => open.push(c), ')' | ']' | '}' => if open.pop().is_none() { break }, '"' => if let Some(x) = self.quoted(e, '"') { e = x; continue }, _ => {} }
                            e += c.len_utf8();
                        }
                        vec![next(e, Val::Name(Name::new(&self.text[q..e], self.span(q, e))))]
                    }
                    G::Rule { rule, case, min } => {
                        if p.barrier && broken { return vec![] }
                        let r = self.rule(*rule, *case, q, *min, p.ctx);
                        r.iter().map(|f| Path { right: f.right, from_rule: !self.g.rules[*rule].tight, last: f.last, ..next(f.end, Val::Node(f.node.clone())) }).collect()
                    }
                    G::Indented(x) => {
                        // a line break that counts, then a deeper column
                        if !self.text[q..].starts_with('\n') { self.fail(q, "a new line and an indented block".into()); return vec![] }
                        let s = self.skip_all(q);
                        let (outer, c) = (self.ctxs[p.ctx as usize].indent, self.col(s));
                        if s >= self.text.len() || c <= outer { self.fail(s, "an indented block".into()); return vec![] }
                        self.items(x, Path { pos: s, ..p.clone() }, c, tight, |s, e| {
                            let c2 = s.col(e);
                            e >= s.text.len() || c2 < c
                        })
                    }
                    G::Aligned(x) => {
                        if self.text[q..].starts_with('{') && self.allowed(q, p.ctx) { return self.braces(x, &p, q, tight) }
                        let c = self.col(q);
                        if q >= self.text.len() || c <= self.ctxs[p.ctx as usize].indent { return vec![Path { val: Pv::L(Chain(None)), ..p }] }
                        self.items(x, Path { pos: q, ..p.clone() }, c, tight, |_, _| true)
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
    /// Items that start in the same column.
    fn items(&mut self, x: &'a G, p: Path, col: i32, tight: bool, may_stop: impl Fn(&mut Self, usize) -> bool) -> Vec<Path> {
        let outer = p.ctx;
        let mut stops: Vec<Path> = vec![];
        let mut front = vec![Path { val: Pv::L(Chain(None)), ..p }];
        while !front.is_empty() {
            let mut n: Vec<Path> = vec![];
            for f in front {
                let Pv::L(chain) = f.val.clone() else { unreachable!() };
                let s = self.skip(f.pos);
                self.starts.push(s);
                let mut c = self.ctxs[outer as usize].clone();
                c.indent = col; c.item = if self.g.style == Style::Offside { s } else { 0 };
                let ctx = self.ctx(c);
                for mut r in self.run(x, Path { ctx, pos: s, val: Pv::V(Val::Unit), ..f.clone() }, tight) {
                    if r.pos <= s { continue }
                    r.val = Pv::L(Chain(Some(Rc::new((r.val.get(), chain.clone())))));
                    let mut e = self.skip(r.pos);
                    if self.text[e..].starts_with(';') && self.g.style == Style::Offside { e = self.skip(e + 1); cat(&mut n, Path { pos: e, ..r }); continue }
                    if may_stop(self, e) { cat(&mut stops, Path { ctx: outer, ..r.clone() }) }
                    if e < self.text.len() && self.first_on_line(e) {
                        let c2 = self.col(e);
                        if c2 == col { cat(&mut n, Path { pos: e, ..r }) } else if self.g.style == Style::Indent && c2 > col { self.fail(e, "a line that is not indented deeper".into()) }
                    }
                }
            }
            front = n;
        }
        stops.sort_by_key(|x| std::cmp::Reverse(x.pos));
        stops
    }
    fn braces(&mut self, x: &'a G, p: &Path, q: usize, tight: bool) -> Vec<Path> {
        let mut c = self.ctxs[p.ctx as usize].clone();
        c.indent = -1;
        let ctx = self.ctx(c);
        let mut front = vec![Path { pos: q + 1, ctx, val: Pv::L(Chain(None)), ..p.clone() }];
        let mut stops = vec![];
        while !front.is_empty() {
            let mut n = vec![];
            for f in front {
                let e = self.skip(f.pos);
                if self.text[e..].starts_with('}') { stops.push(Path { pos: e + 1, ctx: p.ctx, ..f }); continue }
                let Pv::L(chain) = f.val.clone() else { unreachable!() };
                for mut r in self.run(x, f.clone(), tight) { r.val = Pv::L(Chain(Some(Rc::new((r.val.get(), chain.clone()))))); let e = self.skip(r.pos); if self.text[e..].starts_with(';') { r.pos = e + 1 } cat(&mut n, r) }
            }
            front = n;
        }
        stops
    }
    fn end(&mut self, q: usize) -> Option<usize> {
        if q >= self.text.len() { return Some(q) }
        let c = self.at(q).unwrap();
        if c == '\n' { return Some(self.skip_all(q)) }
        if c == ';' { let e = self.skip(q + 1); return Some(if self.text[e..].starts_with('\n') { self.skip_all(e) } else { e }) }
        // a block that has just ended also ends the statement around it
        if c == '}' || (self.g.style == Style::Indent && self.first_on_line(q)) { return Some(q) }
        None
    }
    fn quiet<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let old = (self.far, std::mem::take(&mut self.expected), self.custom.clone());
        let r = f(self);
        (self.far, self.expected, self.custom) = old;
        r
    }

    // ----- rules -----

    fn rule(&mut self, r: usize, case: Option<usize>, p: usize, min: u16, ctx: u32) -> Rc<Vec<Found>> {
        let key: Key = (r as u32, case.map_or(u32::MAX, |c| c as u32), p, min, ctx);
        if let Some(m) = self.memo.get(&key) { return m.clone() }
        if let Some(a) = self.active.get_mut(&key) { a.1 = true; return a.0.clone() }
        let (far, had) = (self.far, self.expected.len());
        let mut seed: Rc<Vec<Found>> = Rc::new(vec![]);
        let found = loop {
            self.active.insert(key, (seed.clone(), false));
            let mark = self.log.len();
            let f = Rc::new(self.rule_new(r, case, p, min, ctx));
            let used = self.active.remove(&key).unwrap().1;
            // recursion through other rules on the left: repeat until nothing new is found
            if used && f.len() > seed.len() { for k in self.log.drain(mark..) { self.memo.remove(&k); } seed = f; continue }
            break f;
        };
        if found.is_empty() && self.far == p {
            if far < p { self.expected.clear() } else { self.expected.truncate(had) }
            let t = self.g.rules[r].title.clone();
            self.fail(p, t);
        }
        self.memo.insert(key, found.clone());
        self.log.push(key);
        found
    }
    fn blocked(&self, ctx: u32, rule: &str, what: &str) -> bool {
        let w = &self.ctxs[ctx as usize].without;
        !w.is_empty() && w.iter().any(|x| &**x == what || x.strip_prefix(rule).and_then(|y| y.strip_prefix('.')) == Some(what))
    }
    fn rule_new(&mut self, ri: usize, only: Option<usize>, p: usize, min: u16, ctx: u32) -> Vec<Found> {
        let g = self.g;
        let r = &g.rules[ri];
        let mut out: Vec<Found> = vec![];
        if only.is_none() && let Some((end, node)) = self.hole(p) { out.push(Found { end, node, level: TIGHT, right: CLOSED, last: p }) }
        let mut heads: Vec<(Found, i8, usize)> = vec![];
        for (ci, c) in r.cases.iter().enumerate() {
            if c.left.is_some() || only.is_some_and(|o| o != ci) || self.blocked(ctx, &r.name, &c.name) { continue }
            for f in self.case(ri, ci, p, p, None, ctx) {
                // two cases for the same text: `prefer`, then the first one
                if let Some((o, rank, oc)) = heads.iter_mut().find(|h| h.0.end == f.end && h.2 != ci) {
                    if c.rank > *rank { *o = f; *rank = c.rank; *oc = ci } else if c.rank == *rank && !matches!(o.node.from.1, From::Hole) {
                        self.clashes.insert(o.node.id, (format!("{}.{}", r.name, r.cases[*oc].name), format!("{}.{}", r.name, c.name)));
                    }
                    continue;
                }
                heads.push((f, c.rank, ci));
            }
        }
        for (f, ..) in heads { if !out.iter().any(|o| o.end == f.end) { out.push(f) } }
        if only.is_none() {
            for (oi, o) in r.ops.iter().enumerate() {
                if o.fix != Fix::Prefix || self.blocked(ctx, &r.name, &o.symbol) || !self.allowed(p, ctx) { continue }
                let Some(e) = self.lits(&o.lits, p) else { continue };
                // `-` must not take the first half of `--`
                if r.ops.iter().any(|q| q.fix == Fix::Prefix && q.lits[0].text.len() > o.lits[0].text.len() && q.lits[0].text.starts_with(&*o.lits[0].text) && self.text[p..].starts_with(&*q.lits[0].text)) { continue }
                let q = self.skip(e);
                for f in self.rule(ri, None, q, o.level, ctx).iter() {
                    let node = self.op_node(ri, oi, vec![("value".into(), Val::Node(f.node.clone()))], p, f.end);
                    if !out.iter().any(|x| x.end == f.end) { out.push(Found { end: f.end, node, level: o.level, right: o.level.min(f.right), last: f.last }) }
                }
            }
        }
        // everything that can follow a finished piece of the same rule
        let tails = r.cases.iter().any(|c| c.left.is_some()) || r.ops.iter().any(|o| o.fix != Fix::Prefix);
        if tails && only.is_none_or(|o| r.cases[o].left.is_some()) {
            let mut i = 0;
            if only.is_some() { out = self.rule(ri, None, p, 0, ctx).to_vec(); }
            let base = out.len();
            while i < out.len() {
                let l = out[i].clone();
                i += 1;
                let q = self.skip(l.end);
                let mut opts: Vec<(usize, bool, usize)> = vec![]; // (end of the symbol, is an operator, index)
                if only.is_none() && self.allowed(q, ctx) {
                    for (oi, o) in r.ops.iter().enumerate() {
                        if o.fix == Fix::Prefix || self.blocked(ctx, &r.name, &o.symbol) { continue }
                        if let Some(e) = self.lits(&o.lits, q) { opts.push((e, true, oi)) }
                    }
                }
                let longest = opts.iter().map(|o| o.0).max().unwrap_or(q);
                for (ci, c) in r.cases.iter().enumerate() {
                    if c.left.is_none() || only.is_some_and(|o| o != ci) || self.blocked(ctx, &r.name, &c.name) { continue }
                    let first = if let G::Seq(v) = &c.g && let Some(G::Lit(x)) = v.first() { self.lit(x, q) } else { None };
                    opts.push((first.unwrap_or(0), false, ci));
                }
                let longest = opts.iter().map(|o| o.0).max().unwrap_or(0).max(longest);
                for (e, is_op, x) in opts {
                    if e != 0 && e < longest { continue }
                    if is_op {
                        let o = &r.ops[x];
                        let need = if matches!(o.fix, Fix::Right | Fix::None) { o.level + 1 } else { o.level };
                        if o.level < min || l.level < need || o.level >= l.right { continue }
                        if o.fix == Fix::Postfix {
                            let node = self.op_node(ri, x, vec![("value".into(), Val::Node(l.node.clone()))], p, e);
                            if !out.iter().any(|f| f.end == e && f.level == o.level) { out.push(Found { end: e, node, level: o.level, right: CLOSED, last: q }) }
                            continue;
                        }
                        let m = if o.fix == Fix::Right { o.level } else { o.level + 1 };
                        let s = self.skip(e);
                        for f in self.rule(ri, None, s, m, ctx).iter() {
                            if out.iter().any(|x| x.end == f.end && x.level == o.level) { continue }
                            let node = self.op_node(ri, x, vec![("left".into(), Val::Node(l.node.clone())), ("right".into(), Val::Node(f.node.clone()))], p, f.end);
                            out.push(Found { end: f.end, node, level: o.level, right: m.min(f.right), last: f.last });
                        }
                    } else {
                        let c = &r.cases[x];
                        if only.is_none() && (c.level < min || l.level < c.left.as_ref().unwrap().1 || (c.level >= l.right && l.right != CLOSED)) { continue }
                        for f in self.case(ri, x, p, l.end, Some(&l.node), ctx) {
                            if only.is_some() || !out.iter().any(|y| y.end == f.end && y.level == f.level) { out.push(f) }
                        }
                    }
                }
                if only.is_some() && i >= base { break }
            }
            if only.is_some() { out.drain(..base); }
        }
        out.sort_by_key(|f| std::cmp::Reverse(f.end));
        out
    }
    fn lits(&mut self, l: &[Lit], p: usize) -> Option<usize> {
        let mut e = p;
        for (i, x) in l.iter().enumerate() { let q = if i > 0 { self.skip(e) } else { e }; e = self.lit(x, q)? }
        if e == p { return None }
        Some(e)
    }
    fn op_node(&mut self, ri: usize, oi: usize, parts: Vec<(S, Val)>, p: usize, e: usize) -> N {
        let r = &self.g.rules[ri];
        Rc::new(Node { kind: format!("{} {}", r.name, r.ops[oi].symbol).as_str().into(), core: false, parts, span: self.span(p, self.trim(e)), id: fresh_id(), from: (ri as u32, From::Op(oi as u32, 0)), syntax: None })
    }
    fn trim(&self, e: usize) -> usize { self.text[..e].trim_end().len() }
    /// One case at `p`. `left` is what was read before, for cases that start with their own rule.
    fn case(&mut self, ri: usize, ci: usize, start: usize, p: usize, left: Option<&N>, ctx: u32) -> Vec<Found> {
        let g = self.g;
        let r = &g.rules[ri];
        let c = &r.cases[ci];
        let full = format!("{}.{}", r.name, c.name);
        let mut ctx = ctx;
        if !g.tracked.is_empty() && (c.function || g.tracked.contains(&*full) || g.tracked.contains(&r.name)) {
            let mut x = self.ctxs[ctx as usize].clone();
            if c.function { x.inside.push("\0".into()) }
            x.inside.push(r.name.clone()); x.inside.push(full.as_str().into());
            ctx = self.ctx(x);
        }
        let caps = left.map(|l| Rc::new(Cap { label: c.left.as_ref().unwrap().0.clone(), val: Pv::V(Val::Node(l.clone())), prev: None }));
        let path = Path { pos: p, caps, val: Pv::V(Val::Unit), ctx, saved: Saved(None), join: false, barrier: false, from_rule: false, last: p, right: CLOSED };
        let mut out: Vec<Found> = vec![];
        for q in self.run(&c.g, path, r.tight) {
            if out.iter().any(|f| f.end == q.pos) { continue }
            let mut parts = vec![];
            for (l, h) in &c.labels {
                let mut vals = vec![];
                let mut k = &q.caps;
                while let Some(x) = k { if x.label == *l { vals.push(x.val.get()) } k = &x.prev }
                vals.reverse();
                parts.push((l.clone(), match h {
                    Holds::Flag => Val::Bool(vals.iter().any(|v| !v.is_none())),
                    Holds::Many => { let mut o = vec![]; for v in vals { match v { Val::List(x) => o.extend(x.iter().cloned()), Val::None => {} v => o.push(v) } } Val::list(o) }
                    _ => vals.pop().unwrap_or(Val::None),
                }));
            }
            let span = self.span(start, self.trim(q.pos).max(start));
            if let Some(w) = &c.when {
                let last = q.last;
                let k = Cond { labels: parts.clone(), inside: &self.ctxs[ctx as usize].inside.clone(), same_line: !self.text[self.trim(last)..last].contains('\n'), line_start: self.first_on_line(start), types: &self.types.clone(), span };
                match self.host.cond(w, &k) { Ok(true) => {} Ok(false) => { self.fail(start, r.title.clone()); continue } Err(d) => { self.fatal.get_or_insert(d); continue } }
            }
            if let Some(l) = &c.declares && let Some((_, Val::Name(n))) = parts.iter().find(|p| p.0 == *l) && !self.types.contains(&n.text) { self.types.push(n.text.clone()) }
            let kind: S = if r.single { r.name.clone() } else { full.as_str().into() };
            let node = Rc::new(Node { kind, core: false, parts, span, id: fresh_id(), from: (ri as u32, From::Case(ci as u32)), syntax: None });
            let right = if c.right == CLOSED { CLOSED } else { c.right.min(q.right) };
            out.push(Found { end: q.pos, node, level: c.level, right, last: q.last });
        }
        out
    }

    // ----- whole programs -----

    fn once(&mut self, rule: usize) -> Option<N> {
        let p = if matches!(self.g.style, Style::Lines | Style::Indent) { self.skip_all(0) } else { self.skip(0) };
        let indent = match self.g.style { Style::Offside => -1, _ => self.col(p) };
        let ctx = self.ctx(Ctx { indent, item: usize::MAX, ..Ctx::default() });
        let found = self.rule(rule, None, p, 0, ctx);
        for f in found.iter() {
            let e = if matches!(self.g.style, Style::Lines | Style::Indent) { self.skip_all(f.end) } else { self.skip(f.end) };
            if e >= self.text.len() { return Some(f.node.clone()) }
            self.fail(e, "the end of the program".into());
        }
        None
    }
    /// Reads the whole text with one rule, without explaining what is wrong.
    pub fn try_rule(&mut self, rule: usize) -> Res<Option<N>> {
        let r = self.once(rule);
        match self.fatal.take() { Some(d) => Err(d), None => Ok(r) }
    }
    /// The words of a program, for `ling show tokens`.
    pub fn words(&mut self) -> Vec<(usize, usize, String)> {
        let mut lits: Vec<S> = self.g.reserved.iter().cloned().collect();
        fn find(g: &G, out: &mut Vec<S>) { match g { G::Lit(l) => out.push(l.text.clone()), G::Seq(v) | G::Alt(v) => v.iter().for_each(|x| find(x, out)), G::Opt(x) | G::Star(x, _) | G::Label(_, x) | G::Without(x, _) | G::Else(x, _) => find(x, out), G::List { item, sep, .. } => { find(item, out); find(sep, out) } _ => {} } }
        for r in &self.g.rules { for c in &r.cases { find(&c.g, &mut lits) } for o in &r.ops { lits.extend(o.lits.iter().map(|l| l.text.clone())) } }
        let (mut out, mut p) = (vec![], 0);
        loop {
            p = self.skip_all(p);
            if p >= self.text.len() { return out }
            let rest = self.text[p..].to_string();
            let lit = lits.iter().filter(|l| rest.starts_with(&***l) && !(is_word(l) && rest[l.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))).map(|l| p + l.len()).max().unwrap_or(p);
            let (mut end, mut kind) = (lit, if is_word(&rest) { "word" } else { "symbol" }.to_string());
            for t in 0..self.g.tokens.len() { if let Some((e, _)) = self.token(t, p) && e > end { end = e; kind = self.g.tokens[t].name.to_string() } }
            if end == p { end = p + rest.chars().next().unwrap().len_utf8(); kind = "unknown".into() }
            out.push((p, end, kind));
            p = end;
        }
    }
    pub fn far(&self) -> usize { self.far }

    pub fn program(mut self) -> Parsed {
        let mut errors: Vec<Diag> = vec![];
        let whole = self.text.to_string();
        let tree = loop {
            let t = self.once(0);
            if let Some(d) = self.fatal.take() { errors.push(*d); break None }
            if t.is_some() { break t }
            let d = self.explain(&whole);
            if errors.iter().any(|e| e.span == d.span) || errors.len() >= 20 { break None }
            errors.push(d);
            // leave out the piece that is wrong and look for more mistakes after it
            let from = self.starts.iter().copied().filter(|s| *s <= self.far).max().unwrap_or(0);
            let mut to = self.far;
            let mut depth = 0i32;
            while let Some(c) = self.at(to) {
                if depth <= 0 && self.recover.iter().any(|r| self.text[to..].starts_with(&**r)) && to > from { break }
                match c { '{' => depth += 1, '}' if depth <= 0 => break, '}' => { depth -= 1; if depth == 0 { to += 1; break } } ';' if depth <= 0 => { to += 1; break } '\n' if depth <= 0 && matches!(self.g.style, Style::Lines | Style::Indent | Style::Semicolons) => break, _ => {} }
                to += c.len_utf8();
            }
            if to <= from { break None }
            let blank: String = self.text[from..to].bytes().map(|b| if b == b'\n' { '\n' } else { ' ' }).collect();
            self.text = format!("{}{blank}{}", &self.text[..from], &self.text[to..]).as_str().into();
            self.prepare();
            if self.text.trim().is_empty() { break None }
        };
        let mut warnings = vec![];
        if let Some(t) = &tree { self.find_clashes(t, &mut warnings) }
        Parsed { tree: if errors.is_empty() { tree } else { None }, errors, warnings }
    }
    fn find_clashes(&self, n: &N, out: &mut Vec<Diag>) {
        if self.clashes.is_empty() || out.len() > 3 { return }
        if let Some((a, b)) = self.clashes.get(&n.id) {
            out.push(Diag::warning(format!("the grammar can read this in two ways: `{a}` and `{b}`"), n.span).help(format!("`{a}` was used because it is listed first; write `prefer` before the case that should win")));
        }
        for (_, v) in &n.parts { self.clash_val(v, out) }
    }
    fn clash_val(&self, v: &Val, out: &mut Vec<Diag>) { match v { Val::Node(n) => self.find_clashes(n, out), Val::List(l) => l.iter().for_each(|x| self.clash_val(x, out)), _ => {} } }

    fn explain(&mut self, whole: &str) -> Diag {
        let p = self.far;
        let rest = &whole[p..];
        let end = p + match rest.chars().next() {
            None => 0,
            Some('\n') => 0,
            Some(c) if unicode_ident::is_xid_continue(c) => rest.find(|c: char| !unicode_ident::is_xid_continue(c)).unwrap_or(rest.len()),
            Some('"') => self.quoted(p, '"').map_or(1, |e| e - p),
            Some(c) => c.len_utf8(),
        };
        let found = match rest.chars().next() { None => "the end of the file".into(), Some('\n') => "the end of the line".to_string(), _ => format!("`{}`", &whole[p..end]) };
        let mut e = std::mem::take(&mut self.expected);
        let sym = |s: &str| s.starts_with('`');
        // operators and other things that can always follow are noise next to what is really missing
        let g = self.g;
        let follow = |s: &str| { let t = s.trim_matches('`'); g.infix.iter().chain(&g.postfix).any(|x| &**x == t) || g.rules.iter().any(|r| r.cases.iter().any(|c| c.left.is_some() && matches!(&c.g, G::Seq(v) if matches!(v.first(), Some(G::Lit(l)) if &*l.text == t)))) };
        if e.iter().any(|x| !follow(x)) { e.retain(|x| !follow(x)) }
        if e.len() > 1 { e.retain(|x| x != "the end of the program" && x != "something else") }
        e.sort_by_key(|x| (!matches!(x.as_str(), "`)`" | "`]`" | "`}`"), !sym(x)));
        if e.len() > 5 { e.truncate(5) }
        let at = if p >= whole.len() || rest.starts_with('\n') { let q = whole[..p].trim_end().len(); self.span(q.saturating_sub(1), q) } else { self.span(p, end) };
        let list = match e.as_slice() { [] => "something else".to_string(), [a] => a.clone(), [v @ .., l] => format!("{} or {l}", v.join(", ")) };
        let reserved = g.reserved.contains(&whole[p..end]);
        let mut d = match &self.custom { Some((q, m)) if *q == p => Diag::error(m.clone(), at), _ if rest.starts_with('"') && end == p + 1 => Diag::error("this text is never closed", at), _ => Diag::error(format!("expected {list}"), at) }.label(format!("found {found}"));
        if reserved && e.iter().any(|x| x == "a name") { d = d.help(format!("`{}` is a keyword of this language and cannot be used as a name", &whole[p..end])) }
        // the bracket that is still open
        if e.iter().any(|x| matches!(x.as_str(), "`)`" | "`]`" | "`}`")) {
            let mut open = vec![];
            let mut q = 0;
            while q < p { match whole[q..].chars().next().unwrap() { '"' => if let Some(e) = self.quoted(q, '"') { q = e; continue }, c @ ('(' | '[' | '{') => open.push((c, q)), ')' | ']' | '}' => { open.pop(); } _ => {} } q += whole[q..].chars().next().unwrap().len_utf8() }
            if let Some((c, q)) = open.last() && e.contains(&format!("`{}`", match c { '(' => ')', '[' => ']', _ => '}' })) { d = d.note(format!("this `{c}` is still open"), self.span(*q, q + 1)) }
        }
        d
    }
}
