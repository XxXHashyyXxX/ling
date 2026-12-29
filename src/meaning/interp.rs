//! Runs helper code: meanings, constructs, conditions, checks and passes.
use crate::definition::ast::*;
use crate::meaning::core;
use crate::diag::*;
use crate::syntax::grammar::Grammar;
use crate::syntax::parse::{Cond, HOLE, HOLE_END, Host, Parser};

use crate::meaning::value::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub struct EnvNode {
    pub vars: RefCell<Vec<(S, Val, bool)>>,
    pub up: Option<Env>,
}
pub type Env = Rc<EnvNode>;
pub fn env(up: Option<&Env>) -> Env {
    Rc::new(EnvNode {
        vars: RefCell::new(vec![]),
        up: up.cloned(),
    })
}
impl EnvNode {
    pub fn get(&self, n: &str) -> Option<Val> {
        self.vars
            .borrow()
            .iter()
            .rev()
            .find(|v| &*v.0 == n)
            .map(|v| v.1.clone())
            .or_else(|| self.up.as_ref().and_then(|u| u.get(n)))
    }
    pub fn put(&self, n: &str, v: Val) {
        self.vars.borrow_mut().push((n.into(), v, false))
    }
    fn set(&self, n: &str, v: Val) -> Result<(), bool> {
        for x in self.vars.borrow_mut().iter_mut().rev() {
            if &*x.0 == n {
                if !x.2 {
                    return Err(true);
                }
                x.1 = v;
                return Ok(());
            }
        }
        match &self.up {
            Some(u) => u.set(n, v),
            None => Err(false),
        }
    }
}

/// Why helper code stopped before its end.
pub enum Stop {
    Fail(Box<Diag>),
    Return(Val),
    Break,
    Continue,
}
impl std::convert::From<Box<Diag>> for Stop {
    fn from(d: Box<Diag>) -> Stop {
        Stop::Fail(d)
    }
}
pub type R<T> = Result<T, Stop>;

/// A quote after reading: a tree with holes.
pub struct Template {
    pub tree: N,
    pub rule: usize,
    pub codes: Vec<Ex>,
}

/// A language that is ready for use.
pub struct Lang {
    pub def: Def,
    pub g: Grammar,
    pub funcs: HashMap<S, Rc<Func>>,
    pub constructs: HashMap<S, Rc<Construct>>,
    pub analyses: HashMap<S, Rc<Analysis>>,
    pub quotes: RefCell<HashMap<(usize, usize), Rc<Template>>>,
    pub options: HashMap<S, Val>,
    pub conf: crate::typing::check::Conf,
}

pub struct Cx<'l> {
    pub lang: &'l Lang,
    pub diags: Vec<Diag>,
    pub at: Vec<(Span, Option<N>)>,
    pub meanings: HashMap<u32, N>,
    pub steps: u64,
    pub marks: u32,
    pub cond: Option<(Vec<S>, bool, bool, Vec<S>)>,
    pub ck: crate::typing::check::State,
    pub memo: HashMap<S, Vec<(Vec<Val>, Val)>>,
    /// While a quote is used as a pattern, its holes stay in the tree.
    pub keep_holes: bool,
    pub patterns: HashMap<usize, N>,
    /// What the holes of a pattern stood for, for every node that `find` gave.
    found: HashMap<u32, Vec<(S, Val)>>,
}

const WORD_ARGS: &[&str] = &[
    "scope", "in", "result", "capture", "order", "linkage", "overflow", "this", "layout",
];
const LISTS: &[&str] = &[
    "items",
    "parts",
    "params",
    "args",
    "fields",
    "members",
    "variants",
    "arms",
    "cases",
    "catches",
    "entries",
    "values",
    "names",
    "parents",
    "interfaces",
    "type_params",
    "options",
    "bounds",
    "attributes",
    "throws",
    "initializers",
    "type_args",
];
const RAW: &[&str] = &["IntLit", "FloatLit", "TextLit", "CharLit", "BoolLit"];

/// An argument that looks like a value but is used as a pattern.
fn as_pattern(e: &Ex) -> HPat {
    match &*e.k {
        ExK::Quote(q) => HPat::Quote(q.clone()),
        ExK::Make(n, a) => HPat::Node {
            name: n.clone(),
            args: Some(
                a.iter()
                    .map(|a| (a.name.clone(), as_pattern(&a.value)))
                    .collect(),
            ),
        },
        ExK::Cap(n) => HPat::Node {
            name: n.clone(),
            args: None,
        },
        ExK::Var(n) if &**n == "_" => HPat::Any,
        _ => HPat::Value(e.clone()),
    }
}
pub fn fail<T>(m: impl Into<String>, s: Span) -> R<T> {
    Err(Stop::Fail(Box::new(Diag::error(m, s))))
}

/// Turns `$x` in the text of a quote into marks that the parser knows.
fn mark_holes(q: &Quote) -> Res<(String, Vec<Ex>)> {
    let (mut o, mut codes) = (String::new(), vec![]);
    let s = &*q.text;
    let mut i = 0;
    while let Some(c) = s[i..].chars().next() {
        if c != '$' {
            o.push(c);
            i += c.len_utf8();
            continue;
        }
        let r = &s[i + 1..];
        if r.starts_with('$') {
            o.push('$');
            i += 2;
            continue;
        }
        if r.starts_with('{') {
            let mut d = 0;
            let Some(e) = r
                .char_indices()
                .find(|(_, c)| {
                    match c {
                        '{' => d += 1,
                        '}' => d -= 1,
                        _ => {}
                    }
                    d == 0
                })
                .map(|x| x.0)
            else {
                return err("this `${` is never closed", q.span);
            };
            let at = q.span.start as usize + i + 2;
            codes.push(crate::definition::reader::expression(
                &r[1..e],
                Span::new(q.span.file, at, at + e - 1),
            )?);
            o += &format!("{HOLE}#{}{HOLE_END}", codes.len() - 1);
            i += e + 2;
            continue;
        }
        let e = r
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(r.len());
        if e == 0 {
            o.push('$');
            i += 1;
            continue;
        }
        let (name, rest) = r.split_at(e);
        let tail = if rest.starts_with(",...") {
            ",..."
        } else if rest.starts_with("...") {
            "..."
        } else {
            ""
        };
        o += &format!("{HOLE}{name}{tail}{HOLE_END}");
        i += 1 + e + tail.len();
    }
    Ok((o, codes))
}

impl Lang {
    /// Reads a quote. `hint` is the rule in which the quote stands, if there is one.
    pub fn template(&self, q: &Quote, hint: Option<usize>) -> Res<Rc<Template>> {
        let key = (q.id, hint.unwrap_or(usize::MAX));
        if let Some(t) = self.quotes.borrow().get(&key) {
            return Ok(t.clone());
        }
        let (text, codes) = mark_holes(q)?;
        let mut order: Vec<usize> = vec![];
        if let Some(r) = &q.rule {
            let Some(i) = self.g.index.get(r) else {
                return err(format!("there is no rule `{r}`"), q.span);
            };
            order.push(*i);
        } else {
            order.extend(hint);
            // expressions first, then the smaller rules, and whole programs last
            order.extend((0..self.g.rules.len()).filter(|i| !self.g.rules[*i].ops.is_empty()));
            order.extend((1..self.g.rules.len()).filter(|i| self.g.rules[*i].cases.len() > 1));
            order.extend(1..self.g.rules.len());
            order.push(0);
        }
        let mut best = 0;
        let mut seen = vec![];
        for r in order {
            if seen.contains(&r) {
                continue;
            }
            seen.push(r);
            let mut p = Parser::new(&self.g, self, &text, 0, &[]);
            let t = p.try_rule(r)?;
            if let Some(tree) = t {
                let t = Rc::new(Template {
                    tree,
                    rule: r,
                    codes,
                });
                self.quotes.borrow_mut().insert(key, t.clone());
                return Ok(t);
            }
            best = best.max(p.far());
        }
        let clean = |s: &str| s.replace(HOLE, "$").replace(HOLE_END, "");
        let near: String = clean(&text[best..]).chars().take(20).collect();
        Err(Box::new(Diag::error("this quote does not fit the grammar", q.span).label(if near.trim().is_empty() { "it ends too early".to_string() } else { format!("cannot be read from `{}`", near.trim()) }).help("a quote has to be a complete piece of a program in your language; statements often need a `;`")))
    }
}

impl Host for Lang {
    fn cond(&self, e: &Ex, c: &Cond) -> Res<bool> {
        let mut cx = Cx::new(self);
        cx.cond = Some((
            c.inside.to_vec(),
            c.same_line,
            c.line_start,
            c.types.to_vec(),
        ));
        cx.at.push((c.span, None));
        let v = env(None);
        for (l, x) in &c.labels {
            v.put(l, x.clone())
        }
        cx.run(e, &v).map(|v| v.truthy())
    }
    fn scan(&self, f: &S, text: &str, at: usize, file: u32) -> Res<Option<usize>> {
        let mut cx = Cx::new(self);
        let Some(func) = self.funcs.get(f) else {
            return err(format!("there is no function `{f}`"), Span::default());
        };
        // a cursor is a record whose position changes
        let cur = Rc::new(EnvNode {
            vars: RefCell::new(vec![
                ("text".into(), Val::text(text), false),
                ("pos".into(), Val::Int(at as i128), true),
                (
                    "start".into(),
                    Val::Span(Span::new(file, at, at + 1)),
                    false,
                ),
            ]),
            up: None,
        });
        let v = env(None);
        v.put(
            &func.params[0].name,
            Val::Fn(Rc::new(Closure {
                params: vec![],
                body: func.body.clone(),
                env: cur.clone(),
                named: Some("\0cursor".into()),
            })),
        );
        let r = match cx.eval(&func.body, &v) {
            Ok(r) | Err(Stop::Return(r)) => r,
            Err(Stop::Fail(d)) => return Err(d),
            Err(_) => Val::None,
        };
        let Some(Val::Int(p)) = cur.get("pos") else {
            return Ok(None);
        };
        Ok(if r.is_none() || p as usize <= at {
            None
        } else {
            Some(p as usize)
        })
    }
    fn convert(&self, f: &S, text: &str, span: Span) -> Res<Val> {
        let mut cx = Cx::new(self);
        cx.at.push((span, None));
        cx.call_named(f, vec![Val::text(text)], span)
            .map_err(|s| cx.stop_diag(s, span))
    }
}

impl<'l> Cx<'l> {
    pub fn new(lang: &'l Lang) -> Cx<'l> {
        Cx {
            lang,
            diags: vec![],
            at: vec![],
            meanings: HashMap::new(),
            steps: 0,
            marks: 0,
            cond: None,
            ck: Default::default(),
            memo: HashMap::new(),
            keep_holes: false,
            patterns: HashMap::new(),
            found: HashMap::new(),
        }
    }
    pub fn here(&self) -> Span {
        self.at.last().map_or(Span::default(), |a| a.0)
    }
    pub fn stop_diag(&self, s: Stop, at: Span) -> Box<Diag> {
        match s {
            Stop::Fail(d) => d,
            _ => Box::new(Diag::error(
                "`break`, `continue` or `return` is not possible here",
                at,
            )),
        }
    }
    /// Runs helper code from the outside.
    pub fn run(&mut self, e: &Ex, v: &Env) -> Res<Val> {
        match self.eval(e, v) {
            Ok(x) | Err(Stop::Return(x)) => Ok(x),
            Err(s) => Err(self.stop_diag(s, e.span)),
        }
    }
    pub fn show(&self, v: &Val) -> String {
        match v {
            Val::Text(s) | Val::Kind(s) => s.to_string(),
            Val::Name(n) => n.text.to_string(),
            Val::Type(t) => self.zonk(t).to_string(),
            Val::Node(n) => {
                if n.span.file != 0 && n.span.end > n.span.start {
                    return text_of(n.span);
                }
                let mut s = String::new();
                show_node(n, &mut s, 0);
                s
            }
            Val::Float(f) => f.to_string(),
            Val::List(l) => format!(
                "[{}]",
                l.iter()
                    .map(|x| self.show(x))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Val::Data {
                ty,
                variant,
                fields,
            } => {
                if fields.is_empty() {
                    format!("{ty}.{variant}")
                } else {
                    format!(
                        "{variant}({})",
                        fields
                            .iter()
                            .map(|f| self.show(&f.1))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            v => {
                let mut s = String::new();
                show_val(v, &mut s, 0);
                s
            }
        }
    }

    // ----- meanings -----

    /// The Core node that a piece of syntax means.
    pub fn meaning(&mut self, n: &N) -> R<N> {
        if n.core {
            return Ok(n.clone());
        }
        if let Some(m) = self.meanings.get(&n.id) {
            return Ok(m.clone());
        }
        if matches!(n.from.1, From::Hole) {
            return Ok(n.clone());
        }
        if self.at.len() > 3000 {
            return fail("this is nested too deeply", n.span);
        }
        self.at.push((n.span, Some(n.clone())));
        let r = self.meaning_new(n);
        self.at.pop();
        let mut m = match r {
            Ok(v) | Err(Stop::Return(v)) => self.node_of(v, n.span)?,
            Err(s) => return Err(s),
        };
        if m.core {
            m = Rc::new(Node {
                kind: m.kind.clone(),
                core: true,
                parts: m.parts.clone(),
                span: m.span,
                id: m.id,
                from: m.from,
                syntax: Some(n.clone()),
            })
        }
        if !self.keep_holes {
            self.meanings.insert(n.id, m.clone());
        }
        Ok(m)
    }
    /// The pieces of syntax that have this node as their meaning, from the outside in.
    /// `f(x);` as a statement and the expression `f(x)` in it have the same meaning.
    pub fn layers(&self, n: &N) -> Vec<N> {
        let mut out = vec![];
        let mut s = if n.core {
            n.syntax.clone()
        } else {
            Some(n.clone())
        };
        while let Some(x) = s {
            s = match x.parts.as_slice() {
                [(_, Val::Node(y))]
                    if !y.core
                        && matches!((self.meanings.get(&x.id), self.meanings.get(&y.id)), (Some(a), Some(b)) if a.id == b.id) =>
                {
                    Some(y.clone())
                }
                _ => None,
            };
            out.push(x);
        }
        out
    }
    fn meaning_new(&mut self, n: &N) -> R<Val> {
        let lang = self.lang;
        let r = &lang.g.rules[n.from.0 as usize];
        match n.from.1 {
            From::Case(c) => {
                let c = &r.cases[c as usize];
                if let Some(m) = &c.meaning {
                    let v = env(None);
                    for (k, x) in &n.parts {
                        v.put(k, x.clone())
                    }
                    return self.eval(m, &v);
                }
                match n.parts.as_slice() {
                    [] => fail(format!("`{}` has no meaning", n.kind), c.span),
                    [(_, v)] => Ok(v.clone()),
                    p => Err(Stop::Fail(Box::new(
                        Diag::error(
                            format!("`{}` has {} parts but no meaning", n.kind, p.len()),
                            c.span,
                        )
                        .label("add `=>` and say what it does"),
                    ))),
                }
            }
            From::Op(o, _) => {
                let o = &r.ops[o as usize];
                let args: Vec<Val> = n.parts.iter().map(|p| p.1.clone()).collect();
                if o.fix == Fix::Chain
                    && let Val::Node(l) = &args[0]
                    && let From::Op(p, _) = l.from.1
                    && r.ops[p as usize].fix == Fix::Chain
                    && r.ops[p as usize].level == o.level
                {
                    // a < b < c: keep b, so that it is only calculated once
                    let first = self.meaning(l)?;
                    let (mid, rebuilt) = self.keep_right(&first)?;
                    let right = self.apply_op(o, vec![Val::Node(mid), args[1].clone()], n.span)?;
                    let right = self.node_of(right, n.span)?;
                    return Ok(Val::Node(Node::core(
                        "And",
                        vec![
                            ("left".into(), Val::Node(rebuilt)),
                            ("right".into(), Val::Node(right)),
                        ],
                        n.span,
                    )));
                }
                self.apply_op(o, args, n.span)
            }
            _ => Ok(Val::Node(n.clone())),
        }
    }
    /// Stores the right side of a comparison in a variable; gives a use of it and the new comparison.
    fn keep_right(&mut self, n: &N) -> R<(N, N)> {
        if &*n.kind == "And" {
            let r = n.get("right").node().unwrap().clone();
            let (mid, new) = self.keep_right(&r)?;
            return Ok((mid, n.with(|p| p[1].1 = Val::Node(new))));
        }
        let i = n
            .parts
            .iter()
            .rposition(|p| matches!(p.1, Val::Node(_)))
            .unwrap();
        let i = if &*n.kind == "Contains" { 0 } else { i };
        let v = n.parts[i].1.node().unwrap().clone();
        let name = self.fresh("mid");
        let use_ = Node::core(
            "Var",
            vec![("name".into(), Val::Name(name.clone()))],
            v.span,
        );
        let keep = Node::core(
            "Seq",
            vec![(
                "items".into(),
                Val::list(vec![
                    Val::Node(Node::core(
                        "Let",
                        vec![
                            ("name".into(), Val::Name(name)),
                            ("value".into(), Val::Node(v.clone())),
                        ],
                        v.span,
                    )),
                    Val::Node(use_.clone()),
                ]),
            )],
            v.span,
        );
        Ok((use_, n.with(|p| p[i].1 = Val::Node(keep))))
    }
    fn apply_op(&mut self, o: &crate::syntax::grammar::OpG, args: Vec<Val>, span: Span) -> R<Val> {
        if let Some(m) = &o.meaning {
            let f = self.eval(m, &env(None))?;
            return match f {
                Val::Kind(k) => self
                    .make(&k, args.into_iter().map(|a| (None, a)).collect(), span)
                    .map(Val::Node),
                f => self.call(&f, args, m.span),
            };
        }
        let Some(k) = core::default_op(&o.symbol, o.fix) else {
            return Err(Stop::Fail(Box::new(
                Diag::error(
                    format!("the operator `{}` has no meaning", o.symbol),
                    o.span,
                )
                .label(format!("add `=>`, for example `\"{}\" => Add`", o.symbol)),
            )));
        };
        let k = if k == "Rem" && self.lang.conf.floor {
            "Mod"
        } else {
            k
        };
        if k == "Plus" {
            return Ok(args[0].clone());
        }
        if k == "Update" {
            let op = core::default_op(&o.symbol[..o.symbol.len() - 1], o.fix).unwrap();
            return self
                .make(
                    "Update",
                    vec![
                        (None, args[0].clone()),
                        (None, Val::Kind(op.into())),
                        (None, args[1].clone()),
                    ],
                    span,
                )
                .map(Val::Node);
        }
        self.make(k, args.into_iter().map(|a| (None, a)).collect(), span)
            .map(Val::Node)
    }
    pub fn node_of(&mut self, v: Val, span: Span) -> R<N> {
        let lit = |k: &str, v: Val| Ok(Node::core(k, vec![("value".into(), v)], span));
        match v {
            Val::Node(n) => self.meaning(&n),
            Val::List(l) => {
                let mut o = vec![];
                for x in l.iter() {
                    if !x.is_none() {
                        o.push(Val::Node(self.node_of(x.clone(), span)?))
                    }
                }
                Ok(Node::core(
                    "Seq",
                    vec![("items".into(), Val::list(o))],
                    span,
                ))
            }
            Val::Unit => Ok(Node::core("Nothing", vec![], span)),
            Val::Name(n) => {
                let s = n.span;
                Ok(Node::core(
                    "Var",
                    vec![("name".into(), Val::Name(n))],
                    if s.file != 0 { s } else { span },
                ))
            }
            Val::Int(_) => lit("IntLit", v),
            Val::Float(_) => lit("FloatLit", v),
            Val::Text(_) => lit("TextLit", v),
            Val::Bool(_) => lit("BoolLit", v),
            Val::Type(t) => Ok(self.type_node(&t, span)),
            v => fail(
                format!(
                    "a piece of a program is needed here, but this is {}",
                    v.describe()
                ),
                span,
            ),
        }
    }
    /// Builds a Core node or a construct from arguments.
    pub fn make(&mut self, kind: &str, args: Vec<(Option<S>, Val)>, span: Span) -> R<N> {
        let lang = self.lang;
        let (plain, forced) = match kind.strip_prefix("Core.") {
            Some(k) => (k, true),
            None => (kind, false),
        };
        let cons = if forced {
            None
        } else {
            lang.constructs.get(plain)
        };
        let names: Vec<(S, bool)> = if let Some(c) = cons {
            c.params
                .iter()
                .map(|p| {
                    (
                        p.name.clone(),
                        p.default.is_some() || &*p.ty.name == "option",
                    )
                })
                .collect()
        } else if let Some(s) = core::signature(plain) {
            if !s.ready {
                return Err(Stop::Fail(Box::new(
                    Diag::error(format!("not implemented yet: `{plain}`"), span)
                        .help("docs/status.md lists what this version of Ling can do"),
                )));
            }
            s.parts
                .iter()
                .map(|p| (p.name.into(), p.optional))
                .collect()
        } else {
            let mut d = Diag::error(
                format!("there is no Core node or construct called `{plain}`"),
                span,
            );
            let all: Vec<&str> = core::names()
                .into_iter()
                .chain(lang.constructs.keys().map(|k| &**k))
                .collect();
            if let Some(s) = similar(plain, all.into_iter()).first() {
                d = d.help(format!("did you mean `{s}`?"))
            }
            return Err(Stop::Fail(Box::new(d)));
        };
        let mut parts: Vec<(S, Val)> = names.iter().map(|n| (n.0.clone(), Val::None)).collect();
        let mut given = vec![false; names.len()];
        for (i, (n, v)) in args.into_iter().enumerate() {
            match n {
                None => {
                    if i >= names.len() {
                        return fail(
                            format!(
                                "`{plain}` has {} parts, but this gives more: {}",
                                names.len(),
                                names.iter().map(|n| &*n.0).collect::<Vec<_>>().join(", ")
                            ),
                            span,
                        );
                    }
                    parts[i].1 = self.part(plain, &names[i].0, v, span, cons.is_some())?;
                    given[i] = true;
                }
                Some(n) => {
                    let v = self.part(plain, &n, v, span, cons.is_some())?;
                    match parts.iter().position(|p| p.0 == n) {
                        Some(i) => {
                            parts[i].1 = v;
                            given[i] = true
                        }
                        None if cons.is_none()
                            && matches!(
                                &*n,
                                "scope" | "in" | "visibility" | "overflow" | "type"
                            ) =>
                        {
                            parts.push((n, v))
                        }
                        None => {
                            return Err(Stop::Fail(Box::new(
                                Diag::error(format!("`{plain}` has no part called `{n}`"), span)
                                    .help(format!(
                                        "its parts are {}",
                                        names.iter().map(|n| &*n.0).collect::<Vec<_>>().join(", ")
                                    )),
                            )));
                        }
                    }
                }
            }
        }
        for (i, (n, optional)) in names.iter().enumerate() {
            if !given[i]
                && let Some(c) = cons
                && let Some(d) = &c.params[i].default
            {
                parts[i].1 = self.eval(d, &env(None))?;
                continue;
            }
            if !optional && parts[i].1.is_none() && !LISTS.contains(&&**n) {
                return fail(format!("`{plain}` needs the part `{n}`"), span);
            }
            if cons.is_none() && LISTS.contains(&&**n) && parts[i].1.is_none() && !optional {
                parts[i].1 = Val::list(vec![])
            }
        }
        if cons.is_none()
            && plain == "Update"
            && let Val::Kind(k) = parts[1].1.clone()
            && !core::BINARY.contains(&&*k)
        {
            return fail(
                format!("`{k}` is not an operator that `Update` can use"),
                span,
            );
        }
        Ok(Node::core(if forced { kind } else { plain }, parts, span))
    }
    fn part(&mut self, kind: &str, name: &str, v: Val, span: Span, construct: bool) -> R<Val> {
        Ok(match v {
            Val::Node(n) if construct => Val::Node(n),
            Val::Node(n) if LISTS.contains(&name) => {
                let m = self.meaning(&n)?;
                if &*m.kind == "Seq" {
                    m.get("items").clone()
                } else {
                    Val::list(vec![Val::Node(m)])
                }
            }
            Val::Node(n) if name == "name" && !matches!(kind, "ForEach") => {
                let m = self.meaning(&n)?;
                if &*m.kind == "Var" {
                    m.get("name").clone()
                } else {
                    Val::Node(m)
                }
            }
            Val::Node(n) => Val::Node(self.meaning(&n)?),
            Val::List(l) => {
                let l: Vec<Val> = l.iter().filter(|x| !x.is_none()).cloned().collect();
                if construct {
                    return Ok(Val::list(l));
                }
                let mut o = vec![];
                for x in l {
                    let m = self.part(kind, "", x, span, false)?;
                    // a list inside a list of items is spread out
                    if let Val::Node(n) = &m
                        && &*n.kind == "Seq"
                        && n.syntax.is_none()
                        && matches!(name, "members" | "items")
                    {
                        o.extend(n.get("items").items().iter().cloned())
                    } else {
                        o.push(m)
                    }
                }
                if LISTS.contains(&name) || name.is_empty() {
                    Val::list(o)
                } else {
                    Val::Node(Node::core(
                        "Seq",
                        vec![("items".into(), Val::list(o))],
                        span,
                    ))
                }
            }
            Val::Text(t) if matches!(name, "name" | "alias" | "label") && !construct => {
                Val::Name(Name {
                    text: t,
                    span,
                    mark: 0,
                    id: fresh_id(),
                })
            }
            Val::Name(n)
                if matches!(
                    name,
                    "value"
                        | "left"
                        | "right"
                        | "cond"
                        | "object"
                        | "index"
                        | "target"
                        | "source"
                        | "body"
                        | "then"
                        | "otherwise"
                ) && !RAW.contains(&kind)
                    && !construct =>
            {
                let _ = n;
                return Err(Stop::Fail(Box::new(
                    Diag::error(
                        format!("`{kind}` needs a node, but `{name}` is plain text"),
                        span,
                    )
                    .label("a token's value is text")
                    .help("make a node from it: `TextLit(…)` for a text, `Var(…)` for a variable"),
                )));
            }
            Val::Text(_) | Val::Name(_) if name.is_empty() && kind == "Interpolate" => {
                return Err(Stop::Fail(Box::new(
                    Diag::error(
                        "`Interpolate` needs nodes, but this list contains plain text",
                        span,
                    )
                    .label("a token's value is text")
                    .help("make a text literal from it: `TextLit(…)`"),
                )));
            }
            Val::Tuple(t) if !construct => Val::list(t.to_vec()),
            v => v,
        })
    }
    pub fn fresh(&mut self, t: &str) -> Name {
        self.marks += 1;
        Name {
            text: t.into(),
            span: self.here(),
            mark: self.marks,
            id: fresh_id(),
        }
    }

    // ----- quotes -----

    fn hint(&self) -> Option<usize> {
        self.at
            .iter()
            .rev()
            .find_map(|a| a.1.as_ref())
            .map(|n| n.from.0 as usize)
    }
    pub fn quote(&mut self, q: &Quote, v: &Env, hint: Option<usize>) -> R<N> {
        let t = self.lang.template(q, hint)?;
        self.marks += 1;
        let mark = self.marks;
        let span = if self.here().file != 0 {
            self.here()
        } else {
            q.span
        };
        self.fill(&t.tree, &t, v, mark, span, q.span)
    }
    fn fill(&mut self, n: &N, t: &Template, v: &Env, mark: u32, span: Span, q: Span) -> R<N> {
        if matches!(n.from.1, From::Hole) {
            let r = self.hole_val(n, t, v, q)?;
            let id = fresh_id();
            return match r {
                Val::Node(n) => Ok(n),
                Val::Unit | Val::None => Ok(Node::core("Nothing", vec![], span)),
                o => {
                    let mut m = self.node_of(o, span)?;
                    if m.span.file == 0 {
                        m = Rc::new(Node {
                            kind: m.kind.clone(),
                            core: true,
                            parts: m.parts.clone(),
                            span,
                            id,
                            from: m.from,
                            syntax: None,
                        })
                    }
                    Ok(m)
                }
            };
        }
        let mut parts = vec![];
        for (k, x) in &n.parts {
            parts.push((k.clone(), self.fill_val(x, t, v, mark, span, q)?))
        }
        Ok(Rc::new(Node {
            kind: n.kind.clone(),
            core: n.core,
            parts,
            span,
            id: fresh_id(),
            from: n.from,
            syntax: None,
        }))
    }
    fn hole_val(&mut self, n: &N, t: &Template, v: &Env, q: Span) -> R<Val> {
        let name = n.get("name").as_text().unwrap();
        if let Some(i) = name.strip_prefix('#') {
            return self.eval(&t.codes[i.parse::<usize>().unwrap()], v);
        }
        match v.get(&name) {
            Some(x) => Ok(x),
            None if self.keep_holes => Ok(Val::Node(n.clone())),
            None => fail(
                format!("there is no part called `{name}` to put in place of `${name}`"),
                q,
            ),
        }
    }
    fn fill_val(
        &mut self,
        x: &Val,
        t: &Template,
        v: &Env,
        mark: u32,
        span: Span,
        q: Span,
    ) -> R<Val> {
        Ok(match x {
            Val::Node(n) if &*n.kind == "$tok" => match self.hole_val(n, t, v, q)? {
                Val::Node(m) if !matches!(m.from.1, From::Hole) => {
                    let m = self.meaning(&m)?;
                    if &*m.kind == "Var" {
                        m.get("name").clone()
                    } else {
                        return fail(
                            "this hole stands for a name, but the value is not a name",
                            q,
                        );
                    }
                }
                Val::Text(s) => Val::Name(Name {
                    text: s,
                    span,
                    mark: 0,
                    id: fresh_id(),
                }),
                o => o,
            },
            Val::Node(n) => Val::Node(self.fill(n, t, v, mark, span, q)?),
            Val::Name(n) => Val::Name(Name {
                text: n.text.clone(),
                span,
                mark,
                id: fresh_id(),
            }),
            Val::List(l) => {
                let mut o = vec![];
                for x in l.iter() {
                    if let Val::Node(n) = x
                        && matches!(n.from.1, From::Hole)
                        && (n.get("spread").truthy())
                    {
                        match self.hole_val(n, t, v, q)? {
                            Val::List(l) => o.extend(l.iter().cloned()),
                            Val::None => {}
                            x => o.push(x),
                        }
                        continue;
                    }
                    o.push(self.fill_val(x, t, v, mark, span, q)?);
                }
                Val::list(o)
            }
            x => x.clone(),
        })
    }
    /// A quote as a Core node in which holes are still open, for matching.
    pub fn pattern(&mut self, q: &Quote) -> R<N> {
        if let Some(p) = self.patterns.get(&q.id) {
            return Ok(p.clone());
        }
        let t = self.lang.template(q, None)?;
        let old = std::mem::replace(&mut self.keep_holes, true);
        let r = self
            .fill(&t.tree, &t, &env(None), 0, q.span, q.span)
            .and_then(|n| self.meaning(&n));
        self.keep_holes = old;
        let r = r?;
        self.patterns.insert(q.id, r.clone());
        Ok(r)
    }

    // ----- matching -----

    /// Matches a node with the pattern made from a quote.
    pub fn match_node(&mut self, p: &N, n: &N, v: &Env, names: &mut Vec<(S, Name)>) -> R<bool> {
        if &*p.kind == "$" || &*p.kind == "$tok" {
            let name = p.get("name").as_text().unwrap();
            return self.bind_hole(&name, Val::Node(n.clone()), v);
        }
        let n = self.meaning(n)?;
        if p.kind != n.kind {
            return Ok(false);
        }
        if &*p.kind == "Var"
            && let (Val::Name(a), Val::Name(b)) = (p.get("name"), n.get("name"))
        {
            if let Some(x) = names.iter().rev().find(|x| x.0 == a.text) {
                return Ok(x.1.text == b.text && x.1.mark == b.mark);
            }
            return Ok(a.text == b.text && self.is_library(&n));
        }
        let flip = core::COMMUTES.contains(&&*p.kind);
        for turn in 0..if flip { 2 } else { 1 } {
            let mark = v.vars.borrow().len();
            let mut ok = true;
            for (i, (k, x)) in p.parts.iter().enumerate() {
                if flip && i > 1 {
                    break;
                }
                let y = if turn == 1 {
                    n.parts[1 - i].1.clone()
                } else {
                    n.get(k).clone()
                };
                if !self.match_val(x, &y, v, names)? {
                    ok = false;
                    break;
                }
            }
            if ok {
                return Ok(true);
            }
            v.vars.borrow_mut().truncate(mark);
        }
        Ok(false)
    }
    fn bind_hole(&mut self, name: &S, x: Val, v: &Env) -> R<bool> {
        let old = v
            .vars
            .borrow()
            .iter()
            .rev()
            .find(|y| y.0 == *name)
            .map(|y| y.1.clone());
        if let Some(o) = old {
            let same = self.same(&o, &x)?;
            // equal text only means equal values if nothing happens on the way
            return Ok(same
                && match &x {
                    Val::Node(n) => self.is_pure(n)?,
                    _ => true,
                });
        }
        v.put(name, x);
        Ok(true)
    }
    fn match_val(&mut self, p: &Val, x: &Val, v: &Env, names: &mut Vec<(S, Name)>) -> R<bool> {
        match (p, x) {
            (Val::Node(a), Val::Node(b)) => self.match_node(a, b, v, names),
            (Val::Node(a), o) if &*a.kind == "$" || &*a.kind == "$tok" => {
                if o.is_none() {
                    return Ok(false);
                }
                let name = a.get("name").as_text().unwrap();
                self.bind_hole(&name, o.clone(), v)
            }
            (Val::Name(a), Val::Name(b)) => {
                names.push((a.text.clone(), b.clone()));
                Ok(true)
            }
            (Val::List(a), Val::List(b)) => {
                if let Some(Val::Node(l)) = a.last()
                    && matches!(l.from.1, From::Hole)
                    && l.get("spread").truthy()
                {
                    if b.len() + 1 < a.len() {
                        return Ok(false);
                    }
                    for (x, y) in a[..a.len() - 1].iter().zip(b.iter()) {
                        if !self.match_val(x, y, v, names)? {
                            return Ok(false);
                        }
                    }
                    let name = l.get("name").as_text().unwrap();
                    return self.bind_hole(&name, Val::list(b[a.len() - 1..].to_vec()), v);
                }
                if a.len() != b.len() {
                    return Ok(false);
                }
                for (x, y) in a.iter().zip(b.iter()) {
                    if !self.match_val(x, y, v, names)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (a, b) => Ok(a.same(b)),
        }
    }
    pub fn same(&mut self, a: &Val, b: &Val) -> R<bool> {
        Ok(match (a, b) {
            (Val::Type(x), Val::Type(y)) => self.zonk(x) == self.zonk(y),
            (Val::Type(x), Val::Node(n)) | (Val::Node(n), Val::Type(x)) => {
                let n = self.meaning(n)?;
                let t = self.type_of_node(&n)?;
                self.zonk(x) == self.zonk(&t)
            }
            (Val::Node(x), Val::Node(y)) if x.core != y.core || !x.core => {
                let (x, y) = (self.meaning(x)?, self.meaning(y)?);
                self.deep(&Val::Node(x))?.same(&self.deep(&Val::Node(y))?)
            }
            (Val::Node(x), Val::Node(y)) => x.id == y.id || self.deep(a)?.same(&self.deep(b)?),
            _ => a.same(b),
        })
    }
    /// Replaces all syntax inside a node by its meaning.
    pub fn deep(&mut self, v: &Val) -> R<Val> {
        Ok(match v {
            Val::Node(n) => {
                let m = self.meaning(n)?;
                let mut parts = vec![];
                for (k, x) in &m.parts {
                    parts.push((k.clone(), self.deep(x)?))
                }
                Val::Node(Rc::new(Node {
                    kind: m.kind.clone(),
                    core: m.core,
                    parts,
                    span: m.span,
                    id: m.id,
                    from: m.from,
                    syntax: m.syntax.clone(),
                }))
            }
            Val::List(l) => {
                let mut o = vec![];
                for x in l.iter() {
                    o.push(self.deep(x)?)
                }
                Val::list(o)
            }
            v => v.clone(),
        })
    }
    pub fn matches(&mut self, p: &HPat, x: &Val, v: &Env) -> R<bool> {
        Ok(match p {
            HPat::Any => true,
            HPat::Bind(n) => {
                v.put(n, x.clone());
                true
            }
            HPat::None => x.is_none(),
            HPat::Some(p) => !x.is_none() && self.matches(p, x, v)?,
            HPat::Value(e) => {
                let y = self.eval(e, v)?;
                self.same(&y, x)?
            }
            HPat::Tuple(ps) => {
                let i = x.items().to_vec();
                i.len() == ps.len() && {
                    let mut ok = true;
                    for (p, y) in ps.iter().zip(&i) {
                        ok = ok && self.matches(p, y, v)?
                    }
                    ok
                }
            }
            HPat::List(ps, rest) => {
                let Val::List(l) = x else { return Ok(false) };
                if l.len() < ps.len() || (rest.is_none() && l.len() != ps.len()) {
                    return Ok(false);
                }
                for (p, y) in ps.iter().zip(l.iter()) {
                    if !self.matches(p, y, v)? {
                        return Ok(false);
                    }
                }
                if let Some(Some(r)) = rest {
                    v.put(r, Val::list(l[ps.len()..].to_vec()))
                }
                true
            }
            HPat::Quote(q) => {
                let Val::Node(n) = x else { return Ok(false) };
                let p = self.pattern(q)?;
                self.match_node(&p, n, v, &mut vec![])?
            }
            HPat::Node { name, args } => return self.match_kind(name, args.as_ref(), x, v),
        })
    }
    fn match_kind(
        &mut self,
        name: &S,
        args: Option<&Vec<(Option<S>, HPat)>>,
        x: &Val,
        v: &Env,
    ) -> R<bool> {
        let (parts, order): (Vec<(S, Val)>, Vec<S>) = match x {
            Val::Data {
                ty,
                variant,
                fields,
            } => {
                if !(format!("{ty}.{variant}") == **name || variant == name) {
                    return Ok(false);
                }
                (
                    fields.to_vec(),
                    fields.iter().map(|f| f.0.clone()).collect(),
                )
            }
            Val::Kind(k) if &**name == "TypeName" => (
                vec![("name".into(), Val::Text(k.clone()))],
                vec!["name".into()],
            ),
            Val::Kind(k) => return Ok(k == name || k.rsplit('.').next() == Some(name)),
            Val::Type(t) => {
                let t = self.zonk(t);
                let Some((k, parts)) = self.type_parts(&t) else {
                    return Ok(false);
                };
                if k != &**name && !(&**name == "TypeName" && self.named(&t).is_some()) {
                    return Ok(false);
                }
                let parts = if &**name == "TypeName" && k != "TypeName" {
                    vec![("name".into(), Val::Text(self.named(&t).unwrap()))]
                } else {
                    parts
                };
                let o = parts.iter().map(|p| p.0.clone()).collect();
                (parts, o)
            }
            Val::Node(n) => {
                let is_rule = name.contains('.')
                    || (self.lang.g.index.contains_key(name)
                        && core::signature(name).is_none()
                        && !self.lang.constructs.contains_key(name));
                if is_rule {
                    let hit =
                        |n: &N| *n.kind == **name || n.kind.split(['.', ' ']).next() == Some(name);
                    // a case that only wraps another one counts as both
                    let _ = self.meaning(n);
                    let Some(n) = self.layers(n).into_iter().find(|n| hit(n)) else {
                        return Ok(false);
                    };
                    (
                        n.parts.clone(),
                        n.parts.iter().map(|p| p.0.clone()).collect(),
                    )
                } else {
                    let m = self.meaning(n)?;
                    if m.kind != *name && m.kind.strip_prefix("Core.") != Some(name) {
                        return Ok(false);
                    }
                    (
                        m.parts.clone(),
                        m.parts.iter().map(|p| p.0.clone()).collect(),
                    )
                }
            }
            _ => return Ok(false),
        };
        let Some(args) = args else { return Ok(true) };
        for (i, (l, p)) in args.iter().enumerate() {
            let k = match l {
                Some(l) => l.clone(),
                None => match order.get(i) {
                    Some(k) => k.clone(),
                    None => {
                        return fail(
                            format!("`{name}` has only {} parts", order.len()),
                            self.here(),
                        );
                    }
                },
            };
            let y = parts
                .iter()
                .find(|q| q.0 == k)
                .map_or(Val::None, |q| q.1.clone());
            if !self.matches(p, &y, v)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // ----- expressions -----

    pub fn eval(&mut self, e: &Ex, v: &Env) -> R<Val> {
        self.steps += 1;
        if self.steps > 10_000_000 {
            return fail(
                "helper code ran for 10 million steps without finishing",
                e.span,
            );
        }
        Ok(match &*e.k {
            ExK::Int(n) => Val::Int(*n),
            ExK::Float(n) => Val::Float(*n),
            ExK::Bool(b) => Val::Bool(*b),
            ExK::None => Val::None,
            ExK::Unit => Val::Unit,
            ExK::Str(p) => {
                let mut s = String::new();
                for x in p {
                    match x {
                        Piece::Text(t) => s += t,
                        Piece::Code(c) => {
                            let x = self.eval(c, v)?;
                            s += &self.show(&x)
                        }
                    }
                }
                Val::text(&s)
            }
            ExK::Var(n) => match v.get(n) {
                Some(x) => x,
                None if self.lang.funcs.contains_key(n) || self.lang.analyses.contains_key(n) => {
                    Val::Fn(Rc::new(Closure {
                        params: vec![],
                        body: e.clone(),
                        env: v.clone(),
                        named: Some(n.clone()),
                    }))
                }
                None => match crate::typing::types::machine(n) {
                    Some(t) => Val::Type(t),
                    None => match self.lang.options.get(n) {
                        Some(o) => o.clone(),
                        None if self.is_helper(n) => Val::Fn(Rc::new(Closure {
                            params: vec![],
                            body: e.clone(),
                            env: v.clone(),
                            named: Some(n.clone()),
                        })),
                        None => {
                            let mut d = Diag::error(format!("there is no `{n}` here"), e.span);
                            let mut all = vec![];
                            let mut u = Some(v.clone());
                            while let Some(x) = u {
                                all.extend(x.vars.borrow().iter().map(|v| v.0.to_string()));
                                u = x.up.clone()
                            }
                            if let Some(s) = similar(n, all.iter().map(|s| &**s)).first() {
                                d = d.help(format!("did you mean `{s}`?"))
                            }
                            return Err(Stop::Fail(Box::new(d)));
                        }
                    },
                },
            },
            ExK::Cap(n) => {
                if let Some((t, x)) = n.split_once('.')
                    && let Some((_, vs)) = self.lang.def.enums.iter().find(|x| &*x.0 == t)
                {
                    if !vs.iter().any(|y| &*y.0 == x) {
                        return fail(format!("`{t}` has no variant `{x}`"), e.span);
                    }
                    return Ok(Val::Data {
                        ty: t.into(),
                        variant: x.into(),
                        fields: Rc::new(vec![]),
                    });
                }
                if let Some(t) = self.user_type(n)
                    && core::signature(n).is_none()
                {
                    return Ok(Val::Type(t));
                }
                Val::Kind(n.clone())
            }
            ExK::Make(n, a) => {
                let data = n
                    .split_once('.')
                    .and_then(|(t, x)| {
                        self.lang.def.enums.iter().find(|y| &*y.0 == t).map(|y| {
                            (
                                t.to_string(),
                                x.to_string(),
                                y.1.iter().find(|z| &*z.0 == x).map(|z| z.1.clone()),
                            )
                        })
                    })
                    .or_else(|| {
                        self.lang
                            .def
                            .records
                            .iter()
                            .find(|r| r.0 == *n)
                            .map(|r| (n.to_string(), n.to_string(), Some(r.1.clone())))
                    });
                let mut args = vec![];
                for x in a {
                    let y = match (&x.name, &*x.value.k) {
                        (Some(k), ExK::Var(w))
                            if WORD_ARGS.contains(&&**k) && v.get(w).is_none() =>
                        {
                            Val::Text(w.clone())
                        }
                        _ => self.eval(&x.value, v)?,
                    };
                    args.push((x.name.clone(), y));
                }
                if let Some((t, x, params)) = data {
                    let Some(ps) = params else {
                        return fail(format!("`{t}` has no variant `{x}`"), e.span);
                    };
                    let mut f = vec![];
                    for (i, p) in ps.iter().enumerate() {
                        let y = args
                            .iter()
                            .find(|a| a.0.as_ref() == Some(&p.name))
                            .or(args.get(i).filter(|a| a.0.is_none()))
                            .map(|a| a.1.clone());
                        f.push((
                            p.name.clone(),
                            match (y, &p.default) {
                                (Some(y), _) => y,
                                (None, Some(d)) => self.eval(d, v)?,
                                _ => return fail(format!("`{n}` needs `{}`", p.name), e.span),
                            },
                        ));
                    }
                    return Ok(Val::Data {
                        ty: t.as_str().into(),
                        variant: x.as_str().into(),
                        fields: Rc::new(f),
                    });
                }
                let s = if self.here().file != 0 {
                    self.here()
                } else {
                    e.span
                };
                match self.make(n, args, s) {
                    Ok(x) => Val::Node(x),
                    // mistakes in the definition point to the definition
                    Err(Stop::Fail(mut d)) if d.span == s && s != e.span => {
                        d.span = e.span;
                        return Err(Stop::Fail(d));
                    }
                    Err(x) => return Err(x),
                }
            }
            ExK::Call(f, a) => {
                let mut args = vec![];
                let mut named = vec![];
                if let ExK::Field(o, m, safe) = &*f.k {
                    let obj = self.eval(o, v)?;
                    if *safe && obj.is_none() {
                        return Ok(Val::None);
                    }
                    // in `node.find(…)` the argument is a pattern
                    if let Val::Node(n) = &obj
                        && matches!(&**m, "find" | "contains")
                        && a.len() == 1
                        && matches!(&*a[0].value.k, ExK::Quote(_) | ExK::Make(..))
                    {
                        let (p, k) = (as_pattern(&a[0].value), self.meaning(n)?);
                        let (d, mut o) = (self.deep(&Val::Node(k))?, vec![]);
                        self.find_pattern(&d, &p, v, &mut o)?;
                        return Ok(if &**m == "find" {
                            Val::list(o)
                        } else {
                            Val::Bool(!o.is_empty())
                        });
                    }
                    for x in a {
                        let y = self.eval(&x.value, v)?;
                        if let Some(n) = &x.name {
                            named.push((n.clone(), y))
                        } else {
                            args.push(y)
                        }
                    }
                    // `xs.push(x)` changes the variable it is used on
                    if matches!(&**m, "push" | "pop")
                        && let ExK::Var(n) = &*o.k
                        && let Val::List(l) = &obj
                    {
                        let mut l = l.to_vec();
                        let r = if &**m == "push" {
                            l.append(&mut args);
                            Val::Unit
                        } else {
                            l.pop().unwrap_or(Val::None)
                        };
                        self.set_var(v, n, Val::list(l), o.span)?;
                        return Ok(r);
                    }
                    return self.method(obj, m, args, named, e.span);
                }
                if let ExK::Var(n) = &*f.k
                    && v.get(n).is_none()
                {
                    if matches!(
                        &**n,
                        "inside"
                            | "directly_inside"
                            | "names_type"
                            | "names_value"
                            | "same_line"
                            | "at_line_start"
                    ) && self.cond.is_some()
                    {
                        let k = a
                            .first()
                            .map(|a| match &*a.value.k {
                                ExK::Cap(c) => Ok(Val::Kind(c.clone())),
                                _ => self.eval(&a.value, v),
                            })
                            .transpose()?;
                        let (inside, same, start, types) = self.cond.clone().unwrap();
                        let w = k.and_then(|k| k.as_text()).unwrap_or("".into());
                        return Ok(Val::Bool(match &**n {
                            "inside" => inside.contains(&w),
                            "directly_inside" => {
                                inside.iter().rposition(|x| *x == w).is_some_and(|i| {
                                    i > inside.iter().rposition(|x| &**x == "\0").unwrap_or(0)
                                        || !inside.contains(&"\0".into())
                                })
                            }
                            "names_type" => {
                                types.contains(&w)
                                    || self.lang.def.user_types.iter().any(|t| t.0 == w)
                            }
                            "names_value" => !types.contains(&w),
                            "same_line" => same,
                            _ => start,
                        }));
                    }
                    if let Some(func) = self.lang.funcs.get(n).cloned() {
                        let inner = env(None);
                        let mut vals = vec![];
                        for (i, p) in func.params.iter().enumerate() {
                            let x = match a
                                .iter()
                                .find(|x| x.name.as_ref() == Some(&p.name))
                                .or(a.get(i).filter(|x| x.name.is_none()))
                            {
                                Some(x) => self.eval(&x.value, v)?,
                                None => match &p.default {
                                    Some(d) => self.eval(d, &inner)?,
                                    None => {
                                        return fail(
                                            format!("`{n}` needs a value for `{}`", p.name),
                                            e.span,
                                        );
                                    }
                                },
                            };
                            vals.push(x.clone());
                            inner.put(&p.name, x);
                        }
                        if a.len() > func.params.len() {
                            return fail(
                                format!(
                                    "`{n}` takes {} values, but this gives {}",
                                    func.params.len(),
                                    a.len()
                                ),
                                e.span,
                            );
                        }
                        return self.run_func(&func, vals, inner);
                    }
                }
                let func = self.eval(f, v)?;
                for x in a {
                    let y = self.eval(&x.value, v)?;
                    if let Some(n) = &x.name {
                        named.push((n.clone(), y))
                    } else {
                        args.push(y)
                    }
                }
                if let Val::Fn(c) = &func
                    && let Some(n) = &c.named
                    && !named.is_empty()
                {
                    args.extend(
                        std::mem::take(&mut named)
                            .into_iter()
                            .filter(|x| &*x.0 != "at")
                            .map(|x| x.1),
                    );
                    let n = n.clone();
                    return self.helper(&n, args, e.span);
                }
                return self.call(&func, args, e.span);
            }
            ExK::Field(o, f, safe) => {
                let x = self.eval(o, v)?;
                if *safe && x.is_none() {
                    Val::None
                } else {
                    self.field(&x, f, e.span)?
                }
            }
            ExK::Index(o, i) => {
                let x = self.eval(o, v)?;
                let i = self.eval(i, v)?;
                match (&x, &i) {
                    (Val::Map(_), _) => self.map_get(&x, &i)?,
                    (Val::List(l) | Val::Tuple(l), Val::Int(n)) => {
                        let k = if *n < 0 { l.len() as i128 + n } else { *n };
                        match l.get(k as usize) {
                            Some(y) => y.clone(),
                            None => {
                                return fail(
                                    format!("index {n} is outside a list of {} items", l.len()),
                                    e.span,
                                );
                            }
                        }
                    }
                    (Val::List(l), Val::Tuple(r))
                        if r.len() == 3 && matches!(r[2], Val::Kind(_)) =>
                    {
                        let n = l.len() as i128;
                        let g = |v: &Val, d: i128| {
                            if let Val::Int(i) = v {
                                (*i).clamp(0, n)
                            } else {
                                d
                            }
                        };
                        let (a, b) = (g(&r[0], 0), g(&r[1], n));
                        Val::list(l[a as usize..b.max(a) as usize].to_vec())
                    }
                    (Val::List(l), Val::List(r)) => {
                        let mut o = vec![];
                        for k in r.iter() {
                            if let Val::Int(k) = k
                                && let Some(y) = l.get(*k as usize)
                            {
                                o.push(y.clone())
                            }
                        }
                        Val::list(o)
                    }
                    _ => return fail(format!("{} has no items", x.describe()), e.span),
                }
            }
            ExK::Range(a, b, inc) => {
                let g = |s: &mut Self, x: &Option<Ex>| -> R<Option<i128>> {
                    match x {
                        None => Ok(None),
                        Some(e) => match s.eval(e, v)? {
                            Val::Int(n) => Ok(Some(n)),
                            _ => fail("a range needs whole numbers", e.span),
                        },
                    }
                };
                match (g(self, a)?, g(self, b)?) {
                    (Some(a), Some(b)) => {
                        Val::list((a..if *inc { b + 1 } else { b }).map(Val::Int).collect())
                    }
                    (a, b) => Val::Tuple(Rc::new(vec![
                        a.map_or(Val::None, Val::Int),
                        b.map_or(Val::None, Val::Int),
                        Val::Kind("range".into()),
                    ])),
                }
            }
            ExK::List(l) => {
                let mut o = vec![];
                for x in l {
                    o.push(self.eval(x, v)?)
                }
                Val::list(o)
            }
            ExK::Tuple(l) => {
                let mut o = vec![];
                for x in l {
                    o.push(self.eval(x, v)?)
                }
                Val::Tuple(Rc::new(o))
            }
            ExK::Map(l) => {
                let mut o = Val::Map(Rc::new(vec![]));
                for (a, b) in l {
                    let a = match &*a.k {
                        ExK::Var(n) if v.get(n).is_none() => Val::Text(n.clone()),
                        _ => self.eval(a, v)?,
                    };
                    let b = self.eval(b, v)?;
                    o = self.map_set(&o, a, b)?
                }
                o
            }
            ExK::Comp {
                item,
                pat,
                source,
                cond,
            } => {
                let s = self.eval(source, v)?;
                let mut o = vec![];
                for x in self.each(&s, source.span)? {
                    let w = env(Some(v));
                    if !self.matches(pat, &x, &w)? {
                        continue;
                    }
                    if let Some(c) = cond
                        && !self.eval(c, &w)?.truthy()
                    {
                        continue;
                    }
                    o.push(self.eval(item, &w)?);
                }
                Val::list(o)
            }
            ExK::Lambda(p, b) => Val::Fn(Rc::new(Closure {
                params: p.clone(),
                body: b.clone(),
                env: v.clone(),
                named: None,
            })),
            ExK::If(c, a, b) => {
                let w = env(Some(v));
                if self.cond_val(c, &w)? {
                    self.eval(a, &w)?
                } else if let Some(b) = b {
                    self.eval(b, v)?
                } else {
                    Val::Unit
                }
            }
            ExK::Match(x, arms) => {
                let y = self.eval(x, v)?;
                for (p, g, b) in arms {
                    let w = env(Some(v));
                    if self.matches(p, &y, &w)?
                        && match g {
                            Some(g) => self.cond_val(g, &w)?,
                            None => true,
                        }
                    {
                        return self.eval(b, &w);
                    }
                }
                return fail(
                    format!("no case of this `match` fits: {}", self.show(&y)),
                    e.span,
                );
            }
            ExK::Block(b) => {
                let w = env(Some(v));
                let mut r = Val::Unit;
                for x in b {
                    r = self.eval(x, &w)?
                }
                r
            }
            ExK::Bin(op, a, b) => return self.bin(op, a, b, v, e.span),
            ExK::Not(a) => Val::Bool(!self.eval(a, v)?.truthy()),
            ExK::Neg(a) => match self.eval(a, v)? {
                Val::Int(n) => Val::Int(-n),
                Val::Float(n) => Val::Float(-n),
                x => {
                    return fail(
                        format!("`-` needs a number, but this is {}", x.describe()),
                        e.span,
                    );
                }
            },
            ExK::Is(a, p) => {
                let x = self.eval(a, v)?;
                Val::Bool(self.matches(p, &x, v)?)
            }
            ExK::Quote(q) => {
                let h = self.hint();
                Val::Node(self.quote(q, v, h)?)
            }
            ExK::Attempt(b) => {
                let (n, old) = (self.diags.len(), self.snapshot());
                let r = self.eval(b, v);
                let failed = self.diags[n..].iter().any(|d| d.level == Level::Error);
                match r {
                    Ok(x) if !failed => {
                        if x.is_none() {
                            Val::Unit
                        } else {
                            x
                        }
                    }
                    Err(Stop::Fail(_)) | Ok(_) => {
                        self.diags.truncate(n);
                        self.restore(old);
                        Val::None
                    }
                    Err(s) => return Err(s),
                }
            }
            ExK::Report(r) => {
                let msg = self.eval(&r.msg, v)?;
                let mut d = Diag::error(self.show(&msg), self.here());
                d.level = match r.level {
                    "warn" => Level::Warning,
                    "info" => Level::Info,
                    _ => Level::Error,
                };
                if let Some(a) = &r.at {
                    let x = self.eval(a, v)?;
                    if let Some(s) = x.span().filter(|s| s.file != 0) {
                        d.span = s
                    }
                }
                if d.span.file == 0 {
                    d.span = e.span
                }
                for (n, a) in &r.notes {
                    let t = self.eval(n, v)?;
                    if t.is_none() {
                        continue;
                    }
                    let s = match a {
                        Some(a) => self.eval(a, v)?.span().unwrap_or_default(),
                        None => Span::default(),
                    };
                    d.notes.push((self.show(&t), s))
                }
                for h in &r.helps {
                    let t = self.eval(h, v)?;
                    if !t.is_none() {
                        d.helps.push(self.show(&t))
                    }
                }
                for (a, b) in &r.fixes {
                    let s = self.eval(a, v)?.span();
                    let t = self.eval(b, v)?;
                    if let (Some(s), false) = (s, t.is_none()) {
                        let t = self.show(&t);
                        d.helps.push(format!("write `{t}`"));
                        d.fixes.push((s, t))
                    }
                }
                if let Some(c) = &r.code {
                    let c = self.eval(c, v)?;
                    d.code = Some(self.show(&c))
                }
                if let Some(c) = &r.label {
                    let c = self.eval(c, v)?;
                    d.label = Some(self.show(&c))
                }
                if r.level == "fail" {
                    return Err(Stop::Fail(Box::new(d)));
                }
                self.diags.push(d);
                Val::Unit
            }
            ExK::Let(p, x) => {
                let y = self.eval(x, v)?;
                if !self.matches(p, &y, v)? {
                    return fail("the value does not fit this pattern", e.span);
                }
                Val::Unit
            }
            ExK::Var2(n, x) => {
                let y = self.eval(x, v)?;
                v.vars.borrow_mut().push((n.clone(), y, true));
                Val::Unit
            }
            ExK::Set(p, x) => {
                let y = self.eval(x, v)?;
                match &*p.k {
                    ExK::Var(n) => self.set_var(v, n, y, p.span)?,
                    ExK::Index(o, i) => {
                        let ExK::Var(n) = &*o.k else {
                            return fail("only an item of a variable can be changed", p.span);
                        };
                        let old = self.eval(o, v)?;
                        let i = self.eval(i, v)?;
                        let new = match (&old, &i) {
                            (Val::List(l), Val::Int(k)) if (*k as usize) < l.len() => {
                                let mut l = l.to_vec();
                                l[*k as usize] = y;
                                Val::list(l)
                            }
                            (Val::Map(_), _) => self.map_set(&old, i, y)?,
                            _ => return fail("there is no such item", p.span),
                        };
                        self.set_var(v, n, new, p.span)?
                    }
                    _ => {
                        return fail(
                            "nodes and records cannot be changed; use `.with(part: value)` to make a changed copy",
                            p.span,
                        );
                    }
                }
                Val::Unit
            }
            ExK::For(p, s, b) => {
                let s2 = self.eval(s, v)?;
                for x in self.each(&s2, s.span)? {
                    let w = env(Some(v));
                    if !self.matches(p, &x, &w)? {
                        return fail("an item does not fit the pattern of this loop", s.span);
                    }
                    match self.eval(b, &w) {
                        Ok(_) | Err(Stop::Continue) => {}
                        Err(Stop::Break) => break,
                        Err(x) => return Err(x),
                    }
                }
                Val::Unit
            }
            ExK::While(c, b) => {
                loop {
                    let w = env(Some(v));
                    if !self.cond_val(c, &w)? {
                        break;
                    }
                    match self.eval(b, &w) {
                        Ok(_) | Err(Stop::Continue) => {}
                        Err(Stop::Break) => break,
                        Err(x) => return Err(x),
                    }
                }
                Val::Unit
            }
            ExK::Return(x) => {
                let y = match x {
                    Some(x) => self.eval(x, v)?,
                    None => Val::None,
                };
                return Err(Stop::Return(y));
            }
            ExK::Break => return Err(Stop::Break),
            ExK::Continue => return Err(Stop::Continue),
            ExK::Declare(n, ty) => {
                let x = self.eval(n, v)?;
                self.scope_declare(&x, *ty, e.span)?;
                Val::Unit
            }
            ExK::Visit(_) => Val::Unit,
            ExK::Inside(b) => {
                self.eval(b, v)?;
                Val::Unit
            }
        })
    }
    fn cond_val(&mut self, c: &Ex, v: &Env) -> R<bool> {
        match self.eval(c, v)? {
            Val::Bool(b) => Ok(b),
            Val::None => Ok(false),
            Val::Node(_) => fail(
                "a condition has to be true or false, but this is a node; `If(…)` with a capital makes an `if` in the program",
                c.span,
            ),
            x => fail(
                format!(
                    "a condition has to be true or false, but this is {}",
                    x.describe()
                ),
                c.span,
            ),
        }
    }
    fn set_var(&mut self, v: &Env, n: &S, x: Val, s: Span) -> R<()> {
        match v.set(n, x) {
            Ok(()) => Ok(()),
            Err(true) => Err(Stop::Fail(Box::new(
                Diag::error(format!("`{n}` cannot be changed"), s)
                    .help("declare it with `var` instead of `let`"),
            ))),
            Err(false) => fail(format!("there is no variable `{n}`"), s),
        }
    }
    fn each(&mut self, s: &Val, span: Span) -> R<Vec<Val>> {
        Ok(match s {
            Val::List(l) | Val::Tuple(l) | Val::Set(l) => l.to_vec(),
            Val::Map(m) => m
                .iter()
                .map(|(a, b)| Val::Tuple(Rc::new(vec![a.clone(), b.clone()])))
                .collect(),
            Val::None => vec![],
            x => {
                return fail(
                    format!("`for` needs a list, but this is {}", x.describe()),
                    span,
                );
            }
        })
    }
    fn map_get(&mut self, m: &Val, k: &Val) -> R<Val> {
        if let Val::Map(m) = m {
            for (a, b) in m.iter() {
                if a.same(k) {
                    return Ok(b.clone());
                }
            }
        }
        Ok(Val::None)
    }
    fn map_set(&mut self, m: &Val, k: Val, x: Val) -> R<Val> {
        let Val::Map(m) = m else {
            return fail("this is not a map", self.here());
        };
        let mut m = m.to_vec();
        match m.iter_mut().find(|e| e.0.same(&k)) {
            Some(e) => e.1 = x,
            None => m.push((k, x)),
        }
        Ok(Val::Map(Rc::new(m)))
    }

    fn bin(&mut self, op: &'static str, a: &Ex, b: &Ex, v: &Env, span: Span) -> R<Val> {
        let x = self.eval(a, v)?;
        match op {
            "and" => {
                return if !x.truthy() {
                    Ok(Val::Bool(false))
                } else {
                    Ok(Val::Bool(self.eval(b, v)?.truthy()))
                };
            }
            "or" => {
                return if x.truthy() {
                    Ok(Val::Bool(true))
                } else {
                    Ok(Val::Bool(self.eval(b, v)?.truthy()))
                };
            }
            "??" => return if x.is_none() { self.eval(b, v) } else { Ok(x) },
            _ => {}
        }
        let y = self.eval(b, v)?;
        if op == "==" {
            return Ok(Val::Bool(self.same(&x, &y)?));
        }
        if op == "!=" {
            return Ok(Val::Bool(!self.same(&x, &y)?));
        }
        if op == "in" {
            return Ok(Val::Bool(match &y {
                Val::Map(m) => m.iter().any(|e| e.0.same(&x)),
                Val::Text(t) => x.as_text().is_some_and(|x| t.contains(&*x)),
                _ => {
                    let mut r = false;
                    for z in y.items().to_vec() {
                        r = r || self.same(&z, &x)?
                    }
                    r
                }
            }));
        }
        Ok(match (op, &x, &y) {
            ("+", Val::List(p), Val::List(q)) => {
                Val::list(p.iter().chain(q.iter()).cloned().collect())
            }
            ("+", _, _) if x.as_text().is_some() || y.as_text().is_some() => {
                Val::text(&format!("{}{}", self.show(&x), self.show(&y)))
            }
            (_, Val::Int(p), Val::Int(q)) => {
                if matches!(op, "/" | "%") && *q == 0 {
                    return fail("division by zero", span);
                }
                match op {
                    "+" => Val::Int(p + q),
                    "-" => Val::Int(p - q),
                    "*" => Val::Int(p.wrapping_mul(*q)),
                    "/" => Val::Int(p.div_euclid(*q)),
                    "%" => Val::Int(p.rem_euclid(*q)),
                    "<" => Val::Bool(p < q),
                    "<=" => Val::Bool(p <= q),
                    ">" => Val::Bool(p > q),
                    _ => Val::Bool(p >= q),
                }
            }
            (_, Val::Int(_) | Val::Float(_), Val::Int(_) | Val::Float(_)) => {
                let f = |v: &Val| match v {
                    Val::Int(i) => *i as f64,
                    Val::Float(f) => *f,
                    _ => 0.0,
                };
                let (p, q) = (f(&x), f(&y));
                match op {
                    "+" => Val::Float(p + q),
                    "-" => Val::Float(p - q),
                    "*" => Val::Float(p * q),
                    "/" => Val::Float(p / q),
                    "%" => Val::Float(p % q),
                    "<" => Val::Bool(p < q),
                    "<=" => Val::Bool(p <= q),
                    ">" => Val::Bool(p > q),
                    _ => Val::Bool(p >= q),
                }
            }
            _ => match (x.as_text(), y.as_text()) {
                (Some(p), Some(q)) if matches!(op, "<" | "<=" | ">" | ">=") => {
                    Val::Bool(match op {
                        "<" => p < q,
                        "<=" => p <= q,
                        ">" => p > q,
                        _ => p >= q,
                    })
                }
                _ => {
                    return fail(
                        format!(
                            "`{op}` does not work with {} and {}",
                            x.describe(),
                            y.describe()
                        ),
                        span,
                    );
                }
            },
        })
    }

    // ----- calls -----

    fn run_func(&mut self, f: &Rc<Func>, args: Vec<Val>, v: Env) -> R<Val> {
        if f.memo
            && let Some(m) = self.memo.get(&f.name)
            && let Some(x) = m
                .iter()
                .find(|m| m.0.len() == args.len() && m.0.iter().zip(&args).all(|(a, b)| a.same(b)))
        {
            return Ok(x.1.clone());
        }
        if self.at.len() > 4000 {
            return fail(format!("`{}` calls itself too often", f.name), f.span);
        }
        self.at.push((self.here(), None));
        let r = match self.eval(&f.body, &v) {
            Ok(x) | Err(Stop::Return(x)) => Ok(x),
            Err(x) => Err(x),
        };
        self.at.pop();
        let r = r?;
        if f.memo {
            self.memo
                .entry(f.name.clone())
                .or_default()
                .push((args, r.clone()))
        }
        Ok(r)
    }
    pub fn call_named(&mut self, n: &S, args: Vec<Val>, span: Span) -> R<Val> {
        if let Some(f) = self.lang.funcs.get(n).cloned() {
            if f.params.len() < args.len()
                || f.params[args.len()..].iter().any(|p| p.default.is_none())
            {
                return fail(
                    format!(
                        "`{n}` takes {} values, but this gives {}",
                        f.params.len(),
                        args.len()
                    ),
                    span,
                );
            }
            let v = env(None);
            for (i, p) in f.params.iter().enumerate() {
                let x = match args.get(i) {
                    Some(x) => x.clone(),
                    None => self.eval(p.default.as_ref().unwrap(), &v)?,
                };
                v.put(&p.name, x)
            }
            return self.run_func(&f, args, v);
        }
        self.helper(n, args, span)
    }
    pub fn call(&mut self, f: &Val, args: Vec<Val>, span: Span) -> R<Val> {
        match f {
            Val::Fn(c) => {
                if let Some(n) = &c.named {
                    return self.call_named(n, args, span);
                }
                let v = env(Some(&c.env));
                let args =
                    if c.params.len() > 1 && args.len() == 1 && matches!(args[0], Val::Tuple(_)) {
                        args[0].items().to_vec()
                    } else {
                        args
                    };
                if args.len() != c.params.len() {
                    return fail(
                        format!(
                            "this function takes {} values, but gets {}",
                            c.params.len(),
                            args.len()
                        ),
                        span,
                    );
                }
                for (p, x) in c.params.iter().zip(&args) {
                    if !self.matches(p, x, &v)? {
                        return fail("a value does not fit this parameter", span);
                    }
                }
                match self.eval(&c.body, &v) {
                    Ok(x) | Err(Stop::Return(x)) => Ok(x),
                    Err(x) => Err(x),
                }
            }
            Val::Kind(k) => self
                .make(k, args.into_iter().map(|a| (None, a)).collect(), span)
                .map(Val::Node),
            x => fail(format!("{} cannot be called", x.describe()), span),
        }
    }
    fn is_helper(&self, n: &str) -> bool {
        matches!(
            n,
            "once"
                | "fresh"
                | "name"
                | "type_of"
                | "constant"
                | "enclosing"
                | "setting"
                | "set"
                | "print"
                | "debug"
                | "log2"
                | "abs"
                | "round_up"
                | "is_power_of_two"
                | "infer"
                | "check"
                | "require"
                | "same"
                | "unknown"
                | "resolve"
                | "set_type"
                | "element_type"
                | "common_type"
                | "widens"
                | "ordered"
                | "implements"
                | "variant"
                | "type_called"
                | "lookup"
                | "similar"
                | "pure"
                | "readonly"
                | "uses"
                | "count_uses"
                | "cost"
                | "min"
                | "max"
                | "size_of"
                | "check_call"
                | "as_type"
                | "live_variables"
                | "assigned"
                | "in_loop"
        )
    }
    pub fn helper(&mut self, n: &str, args: Vec<Val>, span: Span) -> R<Val> {
        if let Some(a) = self.lang.analyses.get(n).cloned() {
            let Some(x) = args.first() else {
                return fail(format!("`{n}` needs a function to look at"), span);
            };
            return self.run_analysis(&a, x, span);
        }
        let arg = |i: usize| args.get(i).cloned().unwrap_or(Val::None);
        let int = |i: usize| {
            if let Some(Val::Int(n)) = args.get(i) {
                *n
            } else {
                0
            }
        };
        Ok(match n {
            "once" => {
                let x = self.node_of(arg(0), span)?;
                // literals and variables can be repeated safely
                if matches!(
                    &*x.kind,
                    "IntLit" | "FloatLit" | "TextLit" | "BoolLit" | "Nil"
                ) {
                    return Ok(Val::Node(x));
                }
                let name = self.fresh("once");
                let n = Node::core(
                    "$once",
                    vec![
                        ("name".into(), Val::Name(name)),
                        ("value".into(), Val::Node(x.clone())),
                    ],
                    x.span,
                );
                if let Some(k) = &mut self.ck.kept {
                    k.push(n.clone())
                }
                Val::Node(n)
            }
            "fresh" => Val::Name(self.fresh(&arg(0).as_text().unwrap_or("tmp".into()))),
            "name" => {
                let t = arg(0).as_text().unwrap_or("".into());
                Val::Name(Name {
                    text: t,
                    span: self.here(),
                    mark: 0,
                    id: fresh_id(),
                })
            }
            "constant" => {
                let x = self.node_of(arg(0), span)?;
                self.constant(&x)?
            }
            "setting" => {
                let k = arg(0).as_text().unwrap_or("".into());
                match &*k {
                    "arch" => Val::text(std::env::consts::ARCH),
                    "os" => Val::text(std::env::consts::OS),
                    _ => match self.lang.options.get(&k) {
                        Some(x) => x.clone(),
                        None => return fail(format!("there is no `option {k}`"), span),
                    },
                }
            }
            "enclosing" => {
                let k = arg(0);
                let mut r = Val::None;
                for a in self.at.clone().iter().rev().skip(1) {
                    if let Some(n) = &a.1
                        && let Some(k) = k.as_text()
                    {
                        let m = if n.core {
                            n.clone()
                        } else {
                            match self.meanings.get(&n.id) {
                                Some(m) => m.clone(),
                                None => n.clone(),
                            }
                        };
                        if m.kind == k || n.kind == k {
                            r = Val::Node(m);
                            break;
                        }
                    }
                }
                if r.is_none() && k.as_text().as_deref() == Some("Function") {
                    r = self.current_function()
                }
                r
            }
            "set" => {
                let mut o: Vec<Val> = vec![];
                for x in args {
                    if !o.iter().any(|y| y.same(&x)) {
                        o.push(x)
                    }
                }
                Val::Set(Rc::new(o))
            }
            "print" => {
                eprintln!(
                    "{}",
                    args.iter()
                        .map(|a| self.show(a))
                        .collect::<Vec<_>>()
                        .join(" ")
                );
                Val::Unit
            }
            "debug" => {
                let d = self.deep(&arg(0))?;
                let mut s = String::new();
                show_val(&d, &mut s, 0);
                eprintln!("{s}");
                arg(0)
            }
            "log2" => Val::Int((127 - int(0).max(1).leading_zeros()) as i128),
            "abs" => match arg(0) {
                Val::Float(f) => Val::Float(f.abs()),
                _ => Val::Int(int(0).abs()),
            },
            "round_up" => {
                let m = int(1).max(1);
                Val::Int((int(0) + m - 1) / m * m)
            }
            "is_power_of_two" => Val::Bool(int(0) > 0 && int(0) & (int(0) - 1) == 0),
            "min" => Val::Int(int(0).min(int(1))),
            "max" => Val::Int(int(0).max(int(1))),
            _ => return self.semantic(n, args, span),
        })
    }

    // ----- parts and methods -----

    pub fn field(&mut self, x: &Val, f: &str, span: Span) -> R<Val> {
        match x {
            Val::Data { fields, .. } => {
                if let Some(v) = fields.iter().find(|y| &*y.0 == f) {
                    return Ok(v.1.clone());
                }
            }
            Val::Name(n) => match f {
                "text" => return Ok(Val::Text(n.text.clone())),
                "span" => return Ok(Val::Span(n.span)),
                "source" => return Ok(Val::Text(n.text.clone())),
                "length" => return Ok(Val::Int(n.text.chars().count() as i128)),
                "declaration" => return Ok(self.declaration(n)),
                _ => {}
            },
            Val::Text(t) if f == "length" => return Ok(Val::Int(t.chars().count() as i128)),
            Val::Text(_) if f == "text" => return Ok(x.clone()),
            Val::List(l) | Val::Set(l) if f == "length" => return Ok(Val::Int(l.len() as i128)),
            Val::Map(l) if f == "length" => return Ok(Val::Int(l.len() as i128)),
            Val::Span(s) => {
                let (l, c) = line_col(*s);
                let (el, ec) = line_col(Span { start: s.end, ..*s });
                return Ok(match f {
                    "start_line" => Val::Int(l as i128),
                    "start_column" => Val::Int(c as i128),
                    "end_line" => Val::Int(el as i128),
                    "end_column" => Val::Int(ec as i128),
                    "file" => Val::text(&file(s.file).name),
                    _ => return fail(format!("a position has no `{f}`"), span),
                });
            }
            Val::Type(t) => return self.type_field(t, f, span),
            Val::Analysis(a) if f == "at_end" => return Ok(a.at_end.clone()),
            Val::Fn(c) if c.named.as_deref() == Some("\0cursor") && f == "start" => {
                return Ok(c.env.get("start").unwrap());
            }
            Val::Node(n) => {
                if let Some(p) = n.parts.iter().find(|p| &*p.0 == f) {
                    return Ok(p.1.clone());
                }
                match f {
                    "kind" => return Ok(Val::Text(n.kind.clone())),
                    "span" => return Ok(Val::Span(n.span)),
                    "source" => return Ok(Val::text(&text_of(n.span))),
                    "syntax" => return Ok(n.syntax.clone().map_or(Val::None, Val::Node)),
                    _ => {}
                }
                if f == "children" {
                    let mut o = vec![];
                    let m = self.meaning(n)?;
                    for (_, p) in &m.parts {
                        match p {
                            Val::Node(_) => o.push(p.clone()),
                            Val::List(l) => {
                                o.extend(l.iter().filter(|x| matches!(x, Val::Node(_))).cloned())
                            }
                            _ => {}
                        }
                    }
                    return Ok(Val::list(o));
                }
                if f == "type"
                    && core::signature(&n.kind)
                        .is_none_or(|s| !s.parts.iter().any(|p| p.name == "type"))
                {
                    return self.semantic("type_of", vec![x.clone()], span);
                }
                if !n.core {
                    let m = self.meaning(n)?;
                    if m.core {
                        return self.field(&Val::Node(m), f, span);
                    }
                }
                if core::signature(&n.kind).is_some_and(|s| s.parts.iter().any(|p| p.name == f)) {
                    return Ok(Val::None);
                }
                if let Some(v) = self
                    .found
                    .get(&n.id)
                    .and_then(|v| v.iter().find(|v| &*v.0 == f))
                {
                    return Ok(v.1.clone());
                }
                for s in self.layers(n) {
                    if s.parts.iter().any(|p| &*p.0 == f) {
                        return Ok(s.get(f).clone());
                    }
                }
                return Err(Stop::Fail(Box::new(
                    Diag::error(format!("`{}` has no part `{f}`", n.kind), span).help(format!(
                        "its parts are {}",
                        n.parts.iter().map(|p| &*p.0).collect::<Vec<_>>().join(", ")
                    )),
                )));
            }
            _ => {}
        }
        fail(format!("{} has no `{f}`", x.describe()), span)
    }
    fn method(&mut self, x: Val, m: &str, a: Vec<Val>, named: Vec<(S, Val)>, span: Span) -> R<Val> {
        let arg = |i: usize| a.get(i).cloned().unwrap_or(Val::None);
        if let Val::Fn(c) = &x
            && c.named.as_deref() == Some("\0cursor")
        {
            return self.cursor(&c.env.clone(), m, a, span);
        }
        if let Val::Analysis(r) = &x {
            let Val::Node(n) = arg(0) else {
                return fail("this needs a node", span);
            };
            return Ok(match m {
                "before" => r.before(&n),
                "after" => r.after(&n),
                _ => return fail(format!("the result of an analysis has no `{m}`"), span),
            });
        }
        if a.is_empty()
            && matches!(
                m,
                "map"
                    | "filter"
                    | "keep"
                    | "flat_map"
                    | "fold"
                    | "any"
                    | "all"
                    | "find"
                    | "contains"
                    | "index_of"
                    | "sort_by"
                    | "zip"
                    | "group_by"
                    | "split_by"
                    | "add"
                    | "remove"
                    | "union"
                    | "intersect"
                    | "minus"
                    | "get"
                    | "set"
                    | "merge"
                    | "rewrite"
                    | "replace"
            )
        {
            return fail(format!("`{m}` needs a value between the brackets"), span);
        }
        // lists
        if let Val::List(l) | Val::Tuple(l) = &x {
            let l = l.clone();
            let call = |s: &mut Self, f: &Val, v: Val| s.call(f, vec![v], span);
            return Ok(match m {
                "is_empty" => Val::Bool(l.is_empty()),
                "first" => l.first().cloned().unwrap_or(Val::None),
                "last" => l.last().cloned().unwrap_or(Val::None),
                "map" | "keep" | "flat_map" => {
                    let mut o = vec![];
                    for y in l.iter() {
                        let r = call(self, &a[0], y.clone())?;
                        if m == "flat_map" {
                            o.extend(r.items().iter().cloned())
                        } else if m == "map" || !r.is_none() {
                            o.push(r)
                        }
                    }
                    Val::list(o)
                }
                "filter" => {
                    let mut o = vec![];
                    for y in l.iter() {
                        if call(self, &a[0], y.clone())?.truthy() {
                            o.push(y.clone())
                        }
                    }
                    Val::list(o)
                }
                "split_by" => {
                    let (mut o, mut p) = (vec![], vec![]);
                    for y in l.iter() {
                        if call(self, &a[0], y.clone())?.truthy() {
                            o.push(y.clone())
                        } else {
                            p.push(y.clone())
                        }
                    }
                    Val::Tuple(Rc::new(vec![Val::list(o), Val::list(p)]))
                }
                "find" => {
                    for y in l.iter() {
                        if call(self, &a[0], y.clone())?.truthy() {
                            return Ok(y.clone());
                        }
                    }
                    Val::None
                }
                "any" => {
                    for y in l.iter() {
                        if call(self, &a[0], y.clone())?.truthy() {
                            return Ok(Val::Bool(true));
                        }
                    }
                    Val::Bool(false)
                }
                "all" => {
                    for y in l.iter() {
                        if !call(self, &a[0], y.clone())?.truthy() {
                            return Ok(Val::Bool(false));
                        }
                    }
                    Val::Bool(true)
                }
                "fold" => {
                    let mut r = arg(0);
                    for y in l.iter() {
                        r = self.call(&a[1], vec![r, y.clone()], span)?
                    }
                    r
                }
                "contains" => {
                    for y in l.iter() {
                        if self.same(y, &a[0])? {
                            return Ok(Val::Bool(true));
                        }
                    }
                    Val::Bool(false)
                }
                "index_of" => {
                    for (i, y) in l.iter().enumerate() {
                        if self.same(y, &a[0])? {
                            return Ok(Val::Int(i as i128));
                        }
                    }
                    Val::None
                }
                "reverse" => Val::list(l.iter().rev().cloned().collect()),
                "zip" => Val::list(
                    l.iter()
                        .zip(a[0].items())
                        .map(|(p, q)| Val::Tuple(Rc::new(vec![p.clone(), q.clone()])))
                        .collect(),
                ),
                "enumerate" => Val::list(
                    l.iter()
                        .enumerate()
                        .map(|(i, p)| Val::Tuple(Rc::new(vec![Val::Int(i as i128), p.clone()])))
                        .collect(),
                ),
                "pairs" => Val::list(
                    l.windows(2)
                        .map(|w| Val::Tuple(Rc::new(w.to_vec())))
                        .collect(),
                ),
                "join" => {
                    let s = arg(0).as_text().unwrap_or("".into());
                    Val::text(&l.iter().map(|y| self.show(y)).collect::<Vec<_>>().join(&s))
                }
                "sort" | "sort_by" => {
                    let mut k = vec![];
                    for y in l.iter() {
                        k.push((
                            if m == "sort" {
                                y.clone()
                            } else {
                                call(self, &a[0], y.clone())?
                            },
                            y.clone(),
                        ))
                    }
                    k.sort_by(|p, q| match (&p.0, &q.0) {
                        (Val::Int(x), Val::Int(y)) => x.cmp(y),
                        (Val::Float(x), Val::Float(y)) => x.total_cmp(y),
                        _ => p.0.as_text().cmp(&q.0.as_text()),
                    });
                    Val::list(k.into_iter().map(|x| x.1).collect())
                }
                "group_by" => {
                    let mut o = Val::Map(Rc::new(vec![]));
                    for y in l.iter() {
                        let k = call(self, &a[0], y.clone())?;
                        let mut g = self.map_get(&o, &k)?.items().to_vec();
                        g.push(y.clone());
                        o = self.map_set(&o, k, Val::list(g))?
                    }
                    o
                }
                "to_set" => self.helper("set", l.to_vec(), span)?,
                "sum" => {
                    let mut r = Val::Int(0);
                    for y in l.iter() {
                        r = match (&r, y) {
                            (Val::Int(a), Val::Int(b)) => Val::Int(a + b),
                            (Val::Int(a), Val::Float(b)) => Val::Float(*a as f64 + b),
                            (Val::Float(a), Val::Float(b)) => Val::Float(a + b),
                            (Val::Float(a), Val::Int(b)) => Val::Float(a + *b as f64),
                            _ => return fail("`sum` needs numbers", span),
                        }
                    }
                    r
                }
                "min" | "max" => {
                    let s = self.method(x.clone(), "sort", vec![], vec![], span)?;
                    (if m == "min" {
                        s.items().first()
                    } else {
                        s.items().last()
                    })
                    .cloned()
                    .unwrap_or(Val::None)
                }
                _ => return fail(format!("a list has no method `{m}`"), span),
            });
        }
        if let Val::Set(l) = &x {
            let has = |v: &Val| l.iter().any(|y| y.same(v));
            let mk = |v: Vec<Val>| Val::Set(Rc::new(v));
            return Ok(match m {
                "contains" => Val::Bool(has(&a[0])),
                "is_empty" => Val::Bool(l.is_empty()),
                "add" => {
                    if has(&a[0]) {
                        x.clone()
                    } else {
                        mk(l.iter().cloned().chain([arg(0)]).collect())
                    }
                }
                "remove" => mk(l.iter().filter(|y| !y.same(&a[0])).cloned().collect()),
                "union" => mk(l
                    .iter()
                    .cloned()
                    .chain(a[0].items().iter().filter(|y| !has(y)).cloned())
                    .collect()),
                "intersect" => mk(l
                    .iter()
                    .filter(|y| a[0].items().iter().any(|z| z.same(y)))
                    .cloned()
                    .collect()),
                "minus" => mk(l
                    .iter()
                    .filter(|y| !a[0].items().iter().any(|z| z.same(y)))
                    .cloned()
                    .collect()),
                _ => return fail(format!("a set has no method `{m}`"), span),
            });
        }
        if let Val::Map(l) = &x {
            return Ok(match m {
                "get" => self.map_get(&x, &a[0])?,
                "set" => self.map_set(&x, arg(0), arg(1))?,
                "contains" => Val::Bool(l.iter().any(|e| e.0.same(&a[0]))),
                "is_empty" => Val::Bool(l.is_empty()),
                "remove" => Val::Map(Rc::new(
                    l.iter().filter(|e| !e.0.same(&a[0])).cloned().collect(),
                )),
                "keys" => Val::list(l.iter().map(|e| e.0.clone()).collect()),
                "values" => Val::list(l.iter().map(|e| e.1.clone()).collect()),
                "entries" => Val::list(
                    l.iter()
                        .map(|e| Val::Tuple(Rc::new(vec![e.0.clone(), e.1.clone()])))
                        .collect(),
                ),
                "filter" => {
                    let mut o = vec![];
                    for e in l.iter() {
                        if self
                            .call(&a[0], vec![e.0.clone(), e.1.clone()], span)?
                            .truthy()
                        {
                            o.push(e.clone())
                        }
                    }
                    Val::Map(Rc::new(o))
                }
                "merge" => {
                    let mut o = x.clone();
                    let Val::Map(b) = &a[0] else {
                        return fail("`merge` needs a map", span);
                    };
                    for (k, y) in b.iter() {
                        let old = self.map_get(&o, k)?;
                        let n = if old.is_none() {
                            y.clone()
                        } else {
                            self.call(&a[1], vec![old, y.clone()], span)?
                        };
                        o = self.map_set(&o, k.clone(), n)?
                    }
                    o
                }
                _ => return fail(format!("a map has no method `{m}`"), span),
            });
        }
        if let Some(t) = x.as_text() {
            let s = |i: usize| arg(i).as_text().unwrap_or("".into());
            let one = |f: fn(char) -> bool| Val::Bool(!t.is_empty() && t.chars().all(f));
            match m {
                "upper" => return Ok(Val::text(&t.to_uppercase())),
                "lower" => return Ok(Val::text(&t.to_lowercase())),
                "trim" => return Ok(Val::text(t.trim())),
                "split" => return Ok(Val::list(t.split(&*s(0)).map(Val::text).collect())),
                "lines" => return Ok(Val::list(t.lines().map(Val::text).collect())),
                "chars" => {
                    return Ok(Val::list(
                        t.chars().map(|c| Val::text(&c.to_string())).collect(),
                    ));
                }
                "starts_with" => return Ok(Val::Bool(t.starts_with(&*s(0)))),
                "ends_with" => return Ok(Val::Bool(t.ends_with(&*s(0)))),
                "contains" => return Ok(Val::Bool(t.contains(&*s(0)))),
                "replace" => return Ok(Val::text(&t.replace(&*s(0), &s(1)))),
                "repeat" => {
                    return Ok(Val::text(&t.repeat(if let Val::Int(n) = arg(0) {
                        n.max(0) as usize
                    } else {
                        0
                    })));
                }
                "to_int" => return Ok(t.trim().parse().map_or(Val::None, Val::Int)),
                "to_float" => return Ok(t.trim().parse().map_or(Val::None, Val::Float)),
                "is_letter" => return Ok(one(char::is_alphabetic)),
                "is_digit" => return Ok(one(|c| c.is_ascii_digit())),
                "is_space" => return Ok(one(char::is_whitespace)),
                "is_empty" => return Ok(Val::Bool(t.is_empty())),
                _ => {}
            }
        }
        if let Val::Span(p) = &x
            && m == "to"
            && let Some(q) = arg(0).span()
        {
            return Ok(Val::Span(p.to(q)));
        }
        if let Val::Data {
            ty,
            variant,
            fields,
        } = &x
            && m == "with"
        {
            let mut f = fields.to_vec();
            for (n, y) in named {
                match f.iter_mut().find(|z| z.0 == n) {
                    Some(z) => z.1 = y,
                    None => return fail(format!("`{ty}` has no field `{n}`"), span),
                }
            }
            return Ok(Val::Data {
                ty: ty.clone(),
                variant: variant.clone(),
                fields: Rc::new(f),
            });
        }
        if let Val::Type(t) = &x {
            return self.type_method(&t.clone(), m, a, span);
        }
        if let Val::Node(n) = &x {
            return self.node_method(n, m, a, named, span);
        }
        fail(format!("{} has no method `{m}`", x.describe()), span)
    }
    fn node_method(
        &mut self,
        n: &N,
        m: &str,
        a: Vec<Val>,
        named: Vec<(S, Val)>,
        span: Span,
    ) -> R<Val> {
        let arg = |i: usize| a.get(i).cloned().unwrap_or(Val::None);
        let k = self.meaning(n)?;
        Ok(match m {
            "copy" => {
                let d = self.deep(&Val::Node(k))?;
                self.renew(&d)
            }
            "is_empty" => Val::Bool(match &*k.kind {
                "Block" | "Seq" => k.get("items").items().is_empty() && k.get("result").is_none(),
                "Nothing" => true,
                _ => false,
            }),
            "with" => {
                let mut parts = k.parts.clone();
                for (p, v) in named {
                    let v = self.part(
                        &k.kind.clone(),
                        &p,
                        v,
                        span,
                        self.lang.constructs.contains_key(&k.kind),
                    )?;
                    match parts.iter_mut().find(|q| q.0 == p) {
                        Some(q) => q.1 = v,
                        None => return fail(format!("`{}` has no part `{p}`", k.kind), span),
                    }
                }
                Val::Node(Rc::new(Node {
                    kind: k.kind.clone(),
                    core: true,
                    parts,
                    span: k.span,
                    id: fresh_id(),
                    from: k.from,
                    syntax: k.syntax.clone(),
                }))
            }
            "find" => {
                let d = self.deep(&Val::Node(k))?;
                let mut o = vec![];
                self.find_in(&d, &a[0], None, &mut o)?;
                Val::list(o)
            }
            "contains" => {
                let d = self.deep(&Val::Node(k))?;
                let mut o = vec![];
                self.find_in(&d, &a[0], None, &mut o)?;
                Val::Bool(!o.is_empty())
            }
            "replace" => {
                let d = self.deep(&Val::Node(k))?;
                let (x, y) = (self.node_of(arg(0), span)?, self.node_of(arg(1), span)?);
                let xd = self.deep(&Val::Node(x))?;
                self.replace_in(&d, &xd, &y)?
            }
            "rewrite" => {
                let d = self.deep(&Val::Node(k))?;
                self.rewrite_in(&d, &a[0], span)?
            }
            "changes" => {
                let x = self.node_of(arg(0), span)?;
                let d = self.deep(&Val::Node(k))?;
                Val::Bool(self.changes(&d, &x)?)
            }
            "has_attribute" | "attribute" => {
                let w = arg(0).as_text().unwrap_or("".into());
                let at = k.get("attributes").items().iter().find_map(|x| {
                    x.node()
                        .filter(|x| x.get("name").as_text().as_ref() == Some(&w))
                        .cloned()
                });
                if m == "attribute" {
                    at.map_or(Val::None, |x| x.get("args").clone())
                } else {
                    Val::Bool(at.is_some())
                }
            }
            _ => return fail(format!("a node has no method `{m}`"), span),
        })
    }
    fn renew(&mut self, v: &Val) -> Val {
        match v {
            Val::Node(n) => Val::Node(Rc::new(Node {
                kind: n.kind.clone(),
                core: n.core,
                parts: n
                    .parts
                    .iter()
                    .map(|p| (p.0.clone(), self.renew(&p.1)))
                    .collect(),
                span: n.span,
                id: fresh_id(),
                from: n.from,
                syntax: n.syntax.clone(),
            })),
            Val::List(l) => Val::list(l.iter().map(|x| self.renew(x)).collect()),
            Val::Name(n) => Val::Name(Name {
                id: fresh_id(),
                ..n.clone()
            }),
            v => v.clone(),
        }
    }
    fn find_pattern(&mut self, x: &Val, p: &HPat, v: &Env, o: &mut Vec<Val>) -> R<()> {
        match x {
            Val::Node(n) => {
                let w = env(Some(v));
                if self.matches(p, x, &w)? {
                    let holes = w
                        .vars
                        .borrow()
                        .iter()
                        .map(|x| (x.0.clone(), x.1.clone()))
                        .collect();
                    self.found.insert(n.id, holes);
                    o.push(x.clone())
                }
                for (_, y) in &n.parts {
                    self.find_pattern(y, p, v, o)?
                }
            }
            Val::List(l) => {
                for y in l.iter() {
                    self.find_pattern(y, p, v, o)?
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn find_in(&mut self, v: &Val, what: &Val, up: Option<&N>, o: &mut Vec<Val>) -> R<()> {
        let _ = up;
        match v {
            Val::Node(n) => {
                match what {
                    Val::Kind(k) => {
                        if n.kind == *k || self.layers(n).iter().any(|s| s.kind == *k) {
                            o.push(v.clone())
                        }
                    }
                    Val::Node(p) => {
                        let w = env(None);
                        if self.match_node(p, n, &w, &mut vec![])? {
                            o.push(v.clone())
                        }
                    }
                    _ => {}
                }
                for (_, p) in &n.parts {
                    self.find_in(p, what, Some(n), o)?
                }
            }
            Val::List(l) => {
                for x in l.iter() {
                    self.find_in(x, what, None, o)?
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn replace_in(&mut self, v: &Val, x: &Val, y: &N) -> R<Val> {
        if v.same(x) {
            return Ok(Val::Node(y.clone()));
        }
        Ok(match v {
            Val::Node(n) => {
                let mut parts = vec![];
                for (k, p) in &n.parts {
                    parts.push((k.clone(), self.replace_in(p, x, y)?))
                }
                Val::Node(self.same_or_new(n, parts))
            }
            Val::List(l) => {
                let mut o = vec![];
                for p in l.iter() {
                    o.push(self.replace_in(p, x, y)?)
                }
                Val::list(o)
            }
            v => v.clone(),
        })
    }
    /// Keeps a node, and its number, if none of its parts changed.
    pub fn same_or_new(&self, n: &N, parts: Vec<(S, Val)>) -> N {
        fn eq(a: &Val, b: &Val) -> bool {
            match (a, b) {
                (Val::Node(x), Val::Node(y)) => {
                    Rc::ptr_eq(x, y) || x.id == y.id && x.kind == y.kind
                }
                (Val::List(x), Val::List(y)) => {
                    Rc::ptr_eq(x, y)
                        || (x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| eq(p, q)))
                }
                (Val::Node(_) | Val::List(_), _) | (_, Val::Node(_) | Val::List(_)) => false,
                _ => a.same(b),
            }
        }
        if n.parts.iter().zip(&parts).all(|(a, b)| eq(&a.1, &b.1)) {
            return n.clone();
        }
        Rc::new(Node {
            kind: n.kind.clone(),
            core: n.core,
            parts,
            span: n.span,
            id: fresh_id(),
            from: n.from,
            syntax: n.syntax.clone(),
        })
    }
    fn rewrite_in(&mut self, v: &Val, f: &Val, span: Span) -> R<Val> {
        Ok(match v {
            Val::Node(n) => {
                let mut parts = vec![];
                for (k, p) in &n.parts {
                    parts.push((k.clone(), self.rewrite_in(p, f, span)?))
                }
                let n = self.same_or_new(n, parts);
                if matches!(&*n.kind, "Param" | "Arm" | "Catch") {
                    return Ok(Val::Node(n));
                }
                let r = self.call(f, vec![Val::Node(n)], span)?;
                let r = self.node_of(r, span)?;
                Val::Node(r)
            }
            Val::List(l) => {
                let mut o = vec![];
                for p in l.iter() {
                    o.push(self.rewrite_in(p, f, span)?)
                }
                Val::list(o)
            }
            v => v.clone(),
        })
    }
    fn cursor(&mut self, c: &Env, m: &str, a: Vec<Val>, span: Span) -> R<Val> {
        let Some(Val::Text(t)) = c.get("text") else {
            unreachable!()
        };
        let Some(Val::Int(p)) = c.get("pos") else {
            unreachable!()
        };
        let p = p as usize;
        let r = &t[p..];
        let go = |n: usize| {
            let _ = c.set("pos", Val::Int((p + n) as i128));
        };
        Ok(match m {
            "at_end" => Val::Bool(r.is_empty()),
            "peek" => r
                .chars()
                .next()
                .map_or(Val::None, |c| Val::text(&c.to_string())),
            "take_char" => match r.chars().next() {
                Some(c) => {
                    go(c.len_utf8());
                    Val::text(&c.to_string())
                }
                None => Val::None,
            },
            "take" => {
                let w = a[0].as_text().unwrap_or("".into());
                if r.starts_with(&*w) {
                    go(w.len());
                    Val::Bool(true)
                } else {
                    Val::Bool(false)
                }
            }
            "take_while" => {
                let mut n = 0;
                for c in r.chars() {
                    if !self
                        .call(&a[0], vec![Val::text(&c.to_string())], span)?
                        .truthy()
                    {
                        break;
                    }
                    n += c.len_utf8()
                }
                go(n);
                Val::text(&r[..n])
            }
            "take_until" => {
                let w = a[0].as_text().unwrap_or("".into());
                let n = r.find(&*w).unwrap_or(r.len());
                go(n);
                Val::text(&r[..n])
            }
            "take_line" => {
                let n = r.find('\n').unwrap_or(r.len());
                go((n + 1).min(r.len()));
                Val::text(&r[..n])
            }
            _ => return fail(format!("a cursor has no `{m}`"), span),
        })
    }
}
