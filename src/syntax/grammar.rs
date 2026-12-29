//! Turns the rules and tokens of a definition into a form that the parser can follow.
use crate::definition::ast::*;
use crate::diag::*;
use std::collections::{HashMap, HashSet};

/// Precedence of a finished piece, such as a name or a call.
pub const TIGHT: u16 = u16::MAX - 1;
/// Nothing at the end of a piece can take in what follows.
pub const CLOSED: u16 = u16::MAX;

#[derive(Debug)]
pub enum G {
    Lit(Lit),
    Rule { rule: usize, case: Option<usize>, min: u16 },
    Tok(usize),
    Seq(Vec<G>), Alt(Vec<G>),
    Opt(Box<G>), Star(Box<G>, usize),
    List { item: Box<G>, sep: Box<G>, min: usize, trailing: Trailing },
    Label(S, Box<G>),
    And(Box<G>), Not(Box<G>),
    Joined,
    Without(Box<G>, Vec<S>),
    Else(Box<G>, Ex),
    End, Newline, Balanced,
    Indented(Box<G>), Aligned(Box<G>),
    /// A character pattern used directly in a rule.
    Chars(Pat),
}

#[derive(Clone, Debug)]
pub struct Lit { pub text: S, pub word: bool }

/// What a label holds.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Holds { One, Maybe, Many, Flag }

#[derive(Debug)]
pub struct CaseG {
    pub name: S,
    pub g: G,
    pub labels: Vec<(S, Holds)>,
    pub rank: i8,
    pub when: Option<Ex>,
    pub meaning: Option<Ex>,
    pub span: Span,
    /// For cases that start with their own rule: the label of that part, and how tight it has to be.
    pub left: Option<(S, u16)>,
    pub level: u16,
    /// How the last part, if it is the rule itself, takes in what follows.
    pub right: u16,
    /// The label that names a new type, if this case declares one.
    pub declares: Option<S>,
    pub function: bool,
}

#[derive(Debug)]
pub struct OpG { pub lits: Vec<Lit>, pub fix: Fix, pub level: u16, pub meaning: Option<Ex>, pub symbol: S, pub span: Span }

#[derive(Debug)]
pub struct RuleG { pub name: S, pub title: String, pub tight: bool, pub single: bool, pub cases: Vec<CaseG>, pub ops: Vec<OpG> }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Style { Free, Lines, Indent, Offside, Semicolons }

pub struct Grammar {
    pub rules: Vec<RuleG>,
    pub index: HashMap<S, usize>,
    pub tokens: Vec<TokenDef>,
    pub token_index: HashMap<S, usize>,
    pub reserved: HashSet<S>,
    pub skips: Vec<Skip>,
    pub style: Style,
    pub any_case: bool,
    pub never_split: Vec<S>,
    pub ignore_inside: Vec<char>,
    pub continue_with: Option<S>,
    pub continue_before: Option<Vec<S>>,
    /// Rules that `inside(…)` asks about.
    pub tracked: HashSet<S>,
    /// Symbols that can only stand between two values.
    pub infix: Vec<S>,
    pub postfix: Vec<S>,
    pub prefix: Vec<S>,
    /// Tokens whose value is a word, and that therefore compete with keywords.
    pub wordlike: Vec<usize>,
    pub uses_decimal: bool,
}

const BUILTIN: [&str; 5] = ["Integer", "Decimal", "String", "Char", "Name"];

/// `FieldDecl` → `field decl`, with a few common short forms written out.
fn title(name: &str) -> String {
    let known = match name { "Expr" => "an expression", "Stmt" => "a statement", "Param" => "a parameter", "Arg" => "an argument", "Name" => "a name", "Integer" => "a whole number", "Decimal" => "a number", "String" => "a text", "Char" => "a character", "Decl" => "a declaration", _ => "" };
    if !known.is_empty() { return known.into() }
    let mut s = String::new();
    for (i, c) in name.chars().enumerate() { if c.is_uppercase() && i > 0 { s.push(' ') } s.extend(c.to_lowercase()) }
    s = s.replace("decl", "declaration");
    format!("{} {s}", if s.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" })
}

struct Build<'a> { def: &'a Def, index: HashMap<S, usize>, tokens: HashMap<S, usize>, queue: Vec<(S, Rule)>, names: Vec<S>, reserved: HashSet<S>, tracked: HashSet<S> }

pub fn is_word(s: &str) -> bool { s.starts_with(|c: char| unicode_ident::is_xid_start(c) || c == '_') }

/// The settings with this name in a settings block.
pub fn setting<'a>(def: &'a Def, block: &str, name: &str) -> Option<&'a Setting> {
    def.settings.get(block)?.iter().rev().find(|s| &*s.name == name && s.arg.is_none())
}
pub fn word_of(e: &Ex) -> Option<S> {
    match &*e.k { ExK::Var(s) | ExK::Cap(s) => Some(s.clone()), ExK::None => Some("none".into()), ExK::Int(i) => Some(i.to_string().into()), ExK::Bool(b) => Some(b.to_string().into()), ExK::Str(p) => match p.first() { Some(Piece::Text(t)) => Some(t.clone()), _ => None }, _ => None }
}
pub fn words(s: Option<&Setting>) -> Vec<S> { s.map_or(vec![], |s| s.values.iter().filter_map(word_of).collect()) }
/// The first word of a setting, or the default.
pub fn choice(def: &Def, block: &str, name: &str, default: &str) -> S { words(setting(def, block, name)).first().cloned().unwrap_or(default.into()) }

fn walk(e: &Pat, f: &mut dyn FnMut(&Pat)) {
    f(e);
    match &e.k {
        PatK::Seq(v) | PatK::Alt(v) | PatK::Call(_, v) => v.iter().for_each(|p| walk(p, f)),
        PatK::Ref { args, .. } => args.iter().for_each(|p| walk(p, f)),
        PatK::Opt(p) | PatK::Star(p) | PatK::Plus(p) | PatK::Label(_, p) | PatK::And(p) | PatK::Not(p) | PatK::Without(p, _) | PatK::Else(p, _) => walk(p, f),
        PatK::List { item, sep, .. } => { walk(item, f); walk(sep, f) }
        PatK::Except(a, b) => { walk(a, f); walk(b, f) }
        _ => {}
    }
}
fn subst(p: &Pat, params: &[S], args: &[Pat]) -> Pat {
    let b = |p: &Pat| Box::new(subst(p, params, args));
    let v = |v: &[Pat]| v.iter().map(|p| subst(p, params, args)).collect::<Vec<_>>();
    let k = match &p.k {
        PatK::Ref { name, case: None, args: a } if a.is_empty() && params.contains(name) => return args[params.iter().position(|x| x == name).unwrap()].clone(),
        PatK::Ref { name, case, args: a } => PatK::Ref { name: name.clone(), case: case.clone(), args: v(a) },
        PatK::Seq(x) => PatK::Seq(v(x)), PatK::Alt(x) => PatK::Alt(v(x)), PatK::Call(n, x) => PatK::Call(n.clone(), v(x)),
        PatK::Opt(x) => PatK::Opt(b(x)), PatK::Star(x) => PatK::Star(b(x)), PatK::Plus(x) => PatK::Plus(b(x)),
        PatK::Label(n, x) => PatK::Label(n.clone(), b(x)), PatK::And(x) => PatK::And(b(x)), PatK::Not(x) => PatK::Not(b(x)),
        PatK::Without(x, w) => PatK::Without(b(x), w.clone()), PatK::Else(x, m) => PatK::Else(b(x), m.clone()),
        PatK::List { item, sep, min, trailing } => PatK::List { item: b(item), sep: b(sep), min: *min, trailing: *trailing },
        o => o.clone(),
    };
    Pat { k, span: p.span }
}
fn key(p: &Pat) -> String {
    match &p.k { PatK::Ref { name, case, args } => format!("{name}{}{}", case.as_ref().map_or(String::new(), |c| format!(".{c}")), if args.is_empty() { String::new() } else { format!("<{}>", args.iter().map(key).collect::<Vec<_>>().join(",")) }), _ => text_of(p.span) }
}

impl Build<'_> {
    fn lit(&mut self, text: &S, soft: bool) -> Lit {
        let word = is_word(text);
        if word && !soft { self.reserved.insert(text.clone()); }
        Lit { text: text.clone(), word }
    }
    fn rule_ref(&mut self, name: &S, args: &[Pat], span: Span) -> Res<usize> {
        if args.is_empty() && let Some(i) = self.index.get(name) { return Ok(*i) }
        let Some(r) = self.def.rules.iter().find(|r| r.name == *name) else {
            let mut d = Diag::error(format!("there is no rule or token called `{name}`"), span);
            let all: Vec<&str> = self.def.rules.iter().map(|r| &*r.name).chain(self.def.tokens.iter().map(|t| &*t.name)).chain(BUILTIN).collect();
            if let Some(s) = similar(name, all.into_iter()).first() { d = d.help(format!("did you mean `{s}`?")) }
            return Err(Box::new(d));
        };
        if r.params.len() != args.len() { return Err(Box::new(Diag::error(format!("`{name}` needs {} rules in `<…>`, but this has {}", r.params.len(), args.len()), span))) }
        let full: S = format!("{name}<{}>", args.iter().map(key).collect::<Vec<_>>().join(",")).into();
        if let Some(i) = self.index.get(&full) { return Ok(*i) }
        let mut r = r.clone();
        for c in &mut r.cases { c.pat = subst(&c.pat, &r.params, args) }
        let i = self.names.len();
        self.index.insert(full.clone(), i);
        self.names.push(full.clone());
        r.name = full.clone();
        self.queue.push((full, r));
        Ok(i)
    }
    fn pat(&mut self, p: &Pat, me: usize, last: u16) -> Res<G> {
        // `last` is the precedence for the rule itself when it stands at the end
        Ok(match &p.k {
            PatK::Lit { text, soft } => G::Lit(self.lit(text, *soft)),
            PatK::Ref { name, case, args } => {
                if let Some(t) = self.tokens.get(name) { return Ok(G::Tok(*t)) }
                let i = self.rule_ref(name, args, p.span)?;
                let case = match case {
                    None => None,
                    Some(c) => {
                        let r = self.def.rules.iter().find(|r| r.name == *name).unwrap();
                        let Some(k) = r.cases.iter().position(|x| x.name == *c) else {
                            let mut d = Diag::error(format!("`{name}` has no case `{c}`"), p.span);
                            if let Some(s) = similar(c, r.cases.iter().map(|c| &*c.name)).first() { d = d.help(format!("did you mean `{name}.{s}`?")) }
                            return Err(Box::new(d));
                        };
                        Some(k)
                    }
                };
                G::Rule { rule: i, case, min: if i == me && case.is_none() { last } else { 0 } }
            }
            PatK::Word(w) => match &**w { "end" => G::End, "newline" => G::Newline, "balanced" => G::Balanced, _ => G::Chars(p.clone()) },
            PatK::Range(..) | PatK::Except(..) => G::Chars(p.clone()),
            PatK::Call(w, a) => match &**w {
                "indented" => G::Indented(Box::new(self.pat(&a[0], me, 0)?)),
                "aligned" => G::Aligned(Box::new(self.pat(&a[0], me, 0)?)),
                _ => G::Chars(p.clone()),
            },
            PatK::Seq(v) => { let n = v.len(); G::Seq(v.iter().enumerate().map(|(i, x)| self.pat(x, me, if i + 1 == n { last } else { 0 })).collect::<Res<_>>()?) }
            PatK::Alt(v) => G::Alt(v.iter().map(|x| self.pat(x, me, last)).collect::<Res<_>>()?),
            PatK::Opt(x) => G::Opt(Box::new(self.pat(x, me, last)?)),
            PatK::Star(x) => G::Star(Box::new(self.pat(x, me, 0)?), 0),
            PatK::Plus(x) => G::Star(Box::new(self.pat(x, me, 0)?), 1),
            PatK::List { item, sep, min, trailing } => G::List { item: Box::new(self.pat(item, me, 0)?), sep: Box::new(self.pat(sep, me, 0)?), min: *min, trailing: *trailing },
            PatK::Label(n, x) => G::Label(n.clone(), Box::new(self.pat(x, me, last)?)),
            PatK::And(x) => G::And(Box::new(self.pat(x, me, 0)?)),
            PatK::Not(x) => G::Not(Box::new(self.pat(x, me, 0)?)),
            PatK::Joined => G::Joined,
            PatK::Without(x, w) => {
                for w in w {
                    if w.starts_with(char::is_uppercase) && let Some((r, c)) = w.split_once('.') {
                        let ok = self.def.rules.iter().any(|x| &*x.name == r && x.cases.iter().any(|x| &*x.name == c));
                        if !ok { return err(format!("there is no case `{w}`"), p.span) }
                    }
                }
                G::Without(Box::new(self.pat(x, me, last)?), w.clone())
            }
            PatK::Else(x, m) => G::Else(Box::new(self.pat(x, me, last)?), m.clone()),
        })
    }
}

/// Labels in a pattern and what they hold.
fn labels(p: &Pat, holds: Holds, out: &mut Vec<(S, Holds)>) {
    match &p.k {
        PatK::Label(n, x) => {
            let own = match &x.k {
                PatK::Opt(y) if matches!(y.k, PatK::Lit { .. }) => Holds::Flag,
                PatK::Opt(_) => Holds::Maybe,
                PatK::Star(_) | PatK::Plus(_) | PatK::List { .. } => Holds::Many,
                PatK::Call(w, _) if &**w == "indented" || &**w == "aligned" => Holds::Many,
                _ => Holds::One,
            };
            let h = match (holds, own) { (Holds::Many, _) => Holds::Many, (_, Holds::Many) => Holds::Many, (_, Holds::Flag) => Holds::Flag, (Holds::Maybe, _) => Holds::Maybe, (_, o) => o };
            match out.iter_mut().find(|l| l.0 == *n) { Some(l) => if holds == Holds::Many { l.1 = Holds::Many }, None => out.push((n.clone(), h)) }
        }
        PatK::Seq(v) => v.iter().for_each(|x| labels(x, holds, out)),
        PatK::Alt(v) => {
            // a part that is missing in one of the alternatives can be absent
            for x in v { let mut o = vec![]; labels(x, holds, &mut o); for (n, h) in o { let everywhere = v.iter().all(|y| { let mut z = vec![]; labels(y, holds, &mut z); z.iter().any(|q| q.0 == n) }); if !out.iter().any(|l| l.0 == n) { out.push((n, if h == Holds::One && !everywhere { Holds::Maybe } else { h })) } } }
        }
        PatK::Opt(x) => labels(x, if holds == Holds::Many { holds } else { Holds::Maybe }, out),
        PatK::Star(x) | PatK::Plus(x) => labels(x, Holds::Many, out),
        PatK::List { item, .. } => labels(item, Holds::Many, out),
        PatK::Without(x, _) | PatK::Else(x, _) => labels(x, holds, out),
        _ => {}
    }
}
/// A single part without a label is known by the name of its rule in small letters.
fn auto_label(p: &Pat) -> Option<(S, Pat)> {
    let mut n = vec![];
    fn top<'a>(p: &'a Pat, n: &mut Vec<&'a Pat>) {
        match &p.k {
            PatK::Ref { .. } => n.push(p),
            PatK::Star(x) | PatK::Plus(x) | PatK::Opt(x) | PatK::List { item: x, .. } if matches!(x.k, PatK::Ref { .. }) => n.push(p),
            PatK::Without(x, _) if matches!(x.k, PatK::Ref { .. }) => n.push(p),
            PatK::Call(w, _) if &**w == "indented" || &**w == "aligned" => n.push(p),
            PatK::Alt(v) if v.iter().all(|x| matches!(x.k, PatK::Ref { .. })) => n.push(p),
            PatK::Seq(v) => v.iter().for_each(|x| top(x, n)),
            _ => {}
        }
    }
    top(p, &mut n);
    let mut l = vec![];
    labels(p, Holds::One, &mut l);
    if n.len() != 1 || !l.is_empty() { return None }
    let t = n[0];
    let mut name = None;
    walk(t, &mut |q| if let PatK::Ref { name: r, .. } = &q.k && name.is_none() { name = Some(r.clone()) });
    Some((name?.to_lowercase().as_str().into(), t.clone()))
}
fn put_label(p: &Pat, t: &Pat, name: &S) -> Pat {
    if p.span == t.span && std::mem::discriminant(&p.k) == std::mem::discriminant(&t.k) { return Pat { k: PatK::Label(name.clone(), Box::new(p.clone())), span: p.span } }
    match &p.k { PatK::Seq(v) => Pat { k: PatK::Seq(v.iter().map(|x| put_label(x, t, name)).collect()), span: p.span }, _ => p.clone() }
}
/// Whether a pattern is the rule itself, with or without a label.
fn own_label(p: &Pat, me: &str) -> Option<S> {
    match &p.k { PatK::Label(n, x) => match &x.k { PatK::Ref { name, case: None, .. } if &**name == me => Some(n.clone()), PatK::Without(y, _) => own_label(&Pat { k: PatK::Label(n.clone(), y.clone()), span: p.span }, me), _ => None }, _ => None }
}
fn mentions(e: &Ex, names: &[&str]) -> Option<S> {
    match &*e.k {
        ExK::Make(n, a) if names.contains(&&**n) => Some(match a.first().map(|a| &*a.value.k) { Some(ExK::Var(v)) => v.clone(), _ => "".into() }),
        ExK::Make(_, a) => a.iter().find_map(|a| mentions(&a.value, names)),
        ExK::Call(f, a) => mentions(f, names).or_else(|| a.iter().find_map(|a| mentions(&a.value, names))),
        ExK::Field(f, ..) => mentions(f, names),
        ExK::List(v) | ExK::Block(v) => v.iter().find_map(|a| mentions(a, names)),
        ExK::If(_, a, b) => mentions(a, names).or_else(|| b.as_ref().and_then(|b| mentions(b, names))),
        ExK::Match(_, v) => v.iter().find_map(|a| mentions(&a.2, names)),
        ExK::Lambda(_, b) => mentions(b, names),
        _ => None,
    }
}
fn asks_inside(e: &Ex, out: &mut HashSet<S>) {
    match &*e.k {
        ExK::Call(f, a) => { if let ExK::Var(n) = &*f.k && (&**n == "inside" || &**n == "directly_inside") && let Some(a) = a.first() && let ExK::Cap(c) = &*a.value.k { out.insert(c.clone()); } a.iter().for_each(|a| asks_inside(&a.value, out)) }
        ExK::Bin(_, a, b) => { asks_inside(a, out); asks_inside(b, out) }
        ExK::Not(a) => asks_inside(a, out),
        _ => {}
    }
}

pub fn build(def: &Def) -> Res<Grammar> {
    if def.rules.is_empty() { return Err(Box::new(Diag::error("a language needs at least one `rule`", def.span).help("the first rule describes a whole program, for example `rule Program = Stmt*`"))) }
    let mut tokens = def.tokens.clone();
    for n in BUILTIN { if !tokens.iter().any(|t| &*t.name == n) && !def.rules.iter().any(|r| &*r.name == n) { tokens.push(TokenDef { name: n.into(), pat: None, scan: None, conv: Conv::None, span: Span::default() }) } }
    let token_index: HashMap<S, usize> = tokens.iter().enumerate().map(|(i, t)| (t.name.clone(), i)).collect();
    let mut b = Build { def, index: HashMap::new(), tokens: token_index.clone(), queue: vec![], names: vec![], reserved: def.reserved.iter().cloned().collect(), tracked: HashSet::new() };
    for r in def.rules.iter().filter(|r| r.params.is_empty()) {
        if token_index.contains_key(&r.name) { return err(format!("`{}` is both a rule and a token", r.name), r.span) }
        b.index.insert(r.name.clone(), b.names.len());
        b.names.push(r.name.clone());
        b.queue.push((r.name.clone(), r.clone()));
    }
    let mut rules: Vec<Option<RuleG>> = vec![];
    let mut at = 0;
    while at < b.queue.len() {
        let (name, r) = b.queue[at].clone();
        at += 1;
        let me = b.index[&name];
        let level_of = |c: &str| r.table.iter().enumerate().find_map(|(i, l)| l.entries.iter().any(|e| e.case.as_deref() == Some(c)).then_some((i as u16 + 1, l.fix)));
        for l in &r.table { for e in &l.entries { if let Some(c) = &e.case && !r.cases.iter().any(|x| x.name == *c) { return err(format!("the operator table mentions `{c}`, but `{name}` has no such case"), e.span) } } }
        let mut cases = vec![];
        for c in &r.cases {
            let mut pat = c.pat.clone();
            if let Some((n, t)) = auto_label(&pat) { pat = put_label(&pat, &t, &n) }
            let seq: Vec<Pat> = match &pat.k { PatK::Seq(v) => v.clone(), _ => vec![pat.clone()] };
            let left = if seq.len() > 1 { own_label(&seq[0], &r.name) } else { None };
            let ends = seq.len() > 1 && own_label(seq.last().unwrap(), &r.name).is_some();
            let (level, need, last) = match level_of(&c.name) {
                Some((l, f)) => (l, if matches!(f, Fix::Right | Fix::None) { l + 1 } else { l }, if matches!(f, Fix::Left | Fix::None | Fix::Chain) { l + 1 } else { l }),
                None if left.is_some() => (TIGHT, TIGHT, 0),
                None if ends => (0, 0, 0),
                None => (TIGHT, 0, 0),
            };
            let level = if left.is_none() && !ends { TIGHT } else { level };
            let mut ls = vec![];
            labels(&pat, Holds::One, &mut ls);
            let body: Vec<Pat> = if left.is_some() { seq[1..].to_vec() } else { seq };
            let g = b.pat(&Pat { k: PatK::Seq(body), span: pat.span }, me, last)?;
            if let Some(w) = &c.when { asks_inside(w, &mut b.tracked) }
            let declares = c.meaning.as_ref().and_then(|m| mentions(m, &["TypeAlias", "Struct", "Enum", "Class", "Interface", "NewType", "Union"])).filter(|s| !s.is_empty());
            let function = c.meaning.as_ref().is_some_and(|m| mentions(m, &["Function", "Lambda", "Method"]).is_some());
            cases.push(CaseG { name: c.name.clone(), g, labels: ls, rank: c.rank, when: c.when.clone(), meaning: c.meaning.clone(), span: c.span, left: left.map(|l| (l, need)), level, right: if ends { last } else { CLOSED }, declares, function });
        }
        let mut ops = vec![];
        for (i, l) in r.table.iter().enumerate() {
            for e in &l.entries {
                if e.case.is_some() { continue }
                let lits = e.words.iter().map(|w| b.lit(w, false)).collect();
                ops.push(OpG { lits, fix: l.fix, level: i as u16 + 1, meaning: e.meaning.clone(), symbol: e.words.join(" ").into(), span: e.span });
            }
        }
        if cases.is_empty() { return err(format!("the rule `{name}` has no cases"), r.span) }
        while rules.len() <= me { rules.push(None) }
        rules[me] = Some(RuleG { title: r.title.as_ref().map_or_else(|| title(&r.name), |t| t.to_string()), name, tight: r.tight, single: r.single, cases, ops });
    }
    let rules: Vec<RuleG> = rules.into_iter().map(|r| r.unwrap()).collect();
    let style = match &*choice(def, "layout", "style", "free") {
        "free" => Style::Free, "lines" => Style::Lines, "indent" => Style::Indent, "offside" => Style::Offside, "semicolons" => Style::Semicolons,
        o => { let s = setting(def, "layout", "style").unwrap(); return Err(Box::new(Diag::error(format!("`{o}` is not a layout style that is implemented"), s.span).help("the styles are free, lines, semicolons, indent and offside"))) }
    };
    let (mut infix, mut prefix, mut postfix): (Vec<S>, Vec<S>, Vec<S>) = (vec![], vec![], vec![]);
    for r in &rules {
        for o in &r.ops { match o.fix { Fix::Prefix => prefix.push(o.lits[0].text.clone()), Fix::Postfix => postfix.push(o.lits[0].text.clone()), _ => infix.push(o.lits[0].text.clone()) } }
        for c in &r.cases {
            if let G::Seq(v) = &c.g && let Some(G::Lit(l)) = v.first() { if c.left.is_some() { if v.len() == 1 { postfix.push(l.text.clone()) } else { infix.push(l.text.clone()) } } else { prefix.push(l.text.clone()) } }
        }
    }
    infix.retain(|i| !prefix.contains(i) && !matches!(&**i, "(" | "[" | "{"));
    let ignore = words(setting(def, "layout", "ignore_inside"));
    let wordlike = tokens.iter().enumerate().filter(|(_, t)| &*t.name == "Name" || (t.pat.is_some() && matches!(t.conv, Conv::None))).map(|(i, _)| i).collect();
    let mut uses_decimal = false;
    for r in &def.rules { for c in &r.cases { walk(&c.pat, &mut |p| if matches!(&p.k, PatK::Ref { name, .. } if &**name == "Decimal") { uses_decimal = true }) } }
    let mut g = Grammar {
        rules, index: b.index, token_index, tokens, reserved: b.reserved, skips: def.skips.clone(), style, uses_decimal,
        any_case: def.header.iter().any(|s| &*s.name == "keywords" && words(Some(s)).first().is_some_and(|w| &**w == "any_case")),
        never_split: words(setting(def, "layout", "never_split")),
        ignore_inside: if ignore.is_empty() { if style == Style::Indent { vec!['(', '[', '{'] } else { vec!['(', '['] } } else { ignore.iter().filter_map(|s| s.chars().next()).collect() },
        continue_with: words(setting(def, "layout", "continue_with")).first().cloned(),
        continue_before: setting(def, "layout", "continue_before").map(|s| words(Some(s))),
        tracked: b.tracked, infix, prefix, postfix, wordlike,
    };
    if g.any_case { g.reserved = g.reserved.iter().map(|s| s.to_lowercase().as_str().into()).collect() }
    Ok(g)
}

