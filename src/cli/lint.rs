//! `ling check`: mistakes in a definition that can be found without a program.
use crate::definition::ast::*;
use crate::diag::*;
use crate::driver::Language;
use std::collections::{HashMap, HashSet};

/// Parts of nodes that hold plain values and not other nodes.
const PLAIN: &[&str] = &["value", "name", "text", "type", "label", "op", "path", "size", "message", "symbol", "library", "module", "alias"];

struct Lint<'a> { l: &'a Language, out: Vec<Diag> }

pub fn check(l: &Language) -> Vec<Diag> {
    let mut c = Lint { l, out: vec![] };
    let def = &l.lang.def;
    for (i, r) in l.lang.g.rules.iter().enumerate() {
        let source = def.rules.iter().filter(|x| x.name == r.name).flat_map(|x| x.cases.iter());
        let pats: HashMap<S, &Pat> = source.map(|x| (x.name.clone(), &x.pat)).collect();
        for k in &r.cases {
            let Some(m) = &k.meaning else { continue };
            let mut toks = HashMap::new();
            if let Some(p) = pats.get(&k.name) { tokens(p, l, &mut toks) }
            let labels: Vec<S> = k.labels.iter().map(|x| x.0.clone()).collect();
            c.meaning(m, Some(i), Some((&labels, &toks)));
        }
        for o in &r.ops { if let Some(m) = &o.meaning { c.meaning(m, Some(i), None) } }
    }
    for k in &def.constructs { for e in [&k.scope, &k.ty, &k.lower].into_iter().flatten() { c.meaning(e, None, None) } }
    for f in def.funcs.iter().chain(def.checks.iter().map(|h| &h.func)).chain(def.passes.iter().map(|h| &h.func)) { c.meaning(&f.body, None, None) }
    for f in &def.library { if let Lib::Func { body, .. } = f { c.meaning(body, None, None) } }
    for o in &def.optimizes {
        for r in &o.rules {
            let mut hint = None;
            if let HPat::Quote(q) = &r.from { match l.lang.template(q, None) { Ok(t) => hint = Some(t.rule), Err(d) => c.out.push(*d) } }
            c.meaning(&r.to, hint, None)
        }
    }
    c.unused();
    c.out
}

fn tokens(p: &Pat, l: &Language, out: &mut HashMap<S, S>) {
    match &p.k {
        PatK::Label(n, x) => if let PatK::Ref { name, .. } = &x.k && l.lang.g.token_index.contains_key(name) && !l.lang.g.index.contains_key(name) { out.insert(n.clone(), name.clone()); },
        PatK::Seq(v) | PatK::Alt(v) => for x in v { tokens(x, l, out) },
        PatK::Opt(x) | PatK::Star(x) | PatK::Plus(x) => tokens(x, l, out),
        _ => {}
    }
}

impl Lint<'_> {
    fn known(&self, n: &str) -> bool {
        let d = &self.l.lang.def;
        crate::meaning::core::signature(n).is_some() || self.l.lang.constructs.contains_key(n) || d.records.iter().any(|r| *r.0 == *n) || d.enums.iter().any(|e| *e.0 == *n || e.1.iter().any(|v| *v.0 == *n))
            || self.l.lang.g.index.contains_key(n) || n.contains('.')
    }
    fn meaning(&mut self, e: &Ex, rule: Option<usize>, case: Option<(&[S], &HashMap<S, S>)>) {
        match &*e.k {
            ExK::Quote(q) => if let Err(d) = self.l.lang.template(q, rule) { self.out.push(*d) },
            ExK::Make(n, args) => {
                if !self.known(n) {
                    let mut d = Diag::error(format!("there is no node or construct `{n}`"), Span { end: e.span.start + n.len() as u32, ..e.span }).label("not known");
                    let mut all = crate::meaning::core::names();
                    all.extend(self.l.lang.def.constructs.iter().map(|c| &*c.name));
                    if let Some(x) = similar(n, all.into_iter()).first() { d = d.help(format!("did you mean `{x}`?")) }
                    self.out.push(d);
                } else if let Some(s) = crate::meaning::core::signature(n) && !self.l.lang.constructs.contains_key(n) {
                    if !s.ready { self.out.push(Diag::warning(format!("not implemented yet: programs that use `{n}` cannot be compiled"), Span { end: e.span.start + n.len() as u32, ..e.span })) }
                    for (i, a) in args.iter().enumerate() {
                        let part = match &a.name { Some(x) => s.parts.iter().find(|p| p.name == &**x), None => s.parts.get(i) };
                        if part.is_none() && a.name.as_ref().is_some_and(|x| matches!(&**x, "scope" | "in" | "visibility" | "overflow" | "type")) { continue }
                        let Some(part) = part else {
                            let names: Vec<&str> = s.parts.iter().map(|p| p.name).collect();
                            self.out.push(match &a.name { Some(x) => Diag::error(format!("`{n}` has no part `{x}`"), a.value.span), None => Diag::error(format!("`{n}` has only {} parts", names.len()), a.value.span) }.help(format!("the parts are: {}", names.join(", "))));
                            continue;
                        };
                        if crate::meaning::core::no_effect(n, part.name) && !matches!(&*a.value.k, ExK::None) { self.out.push(Diag::warning(format!("`{}` of `{n}` has no effect yet", part.name), a.value.span).help("docs/status.md lists what this version of Ling can do")) }
                        let Some((_, toks)) = case else { continue };
                        // the value of a token is plain text or a number, where a node is needed
                        let mut bad = |x: &Ex| if let ExK::Var(v) = &*x.k && let Some(t) = toks.get(v) && &**t != "Name" {
                            let (what, fix) = match &**t { "Integer" => ("a plain number", "IntLit"), "Decimal" => ("a plain number", "FloatLit"), _ => ("plain text", "TextLit") };
                            self.out.push(Diag::error(format!("`{n}` needs nodes, but `{v}` is {what}"), x.span).label(format!("a token's value is {}", what.trim_start_matches("plain "))).help(format!("make a {} literal from it: {fix}({v})", if fix == "TextLit" { "text" } else { "number" })));
                        };
                        if let ExK::List(v) = &*a.value.k { v.iter().for_each(&mut bad) } else if !PLAIN.contains(&part.name) || matches!(&**n, "Print" | "Return" | "Let" | "Assign" | "Throw") && part.name == "value" { bad(&a.value) }
                    }
                }
                for a in args {
                    if let (ExK::Var(v), Some((labels, _))) = (&*a.value.k, case) && !labels.contains(v) && !a.name.as_ref().is_some_and(|n| matches!(&**n, "scope" | "in" | "result" | "capture" | "order" | "linkage" | "overflow" | "this" | "layout")) && !self.l.lang.funcs.contains_key(v) && &**v != "call" && crate::typing::types::machine(v).is_none() && !matches!(&**v, "text" | "any" | "unit" | "cstring" | "bool" | "char") {
                        let mut d = Diag::error(format!("this case has no part called `{v}`"), a.value.span);
                        d = if let Some(x) = similar(v, labels.iter().map(|x| &**x)).first() { d.help(format!("did you mean `{x}`?")) } else { d.help(format!("give a part of the pattern this name: `{v}:Expr`")) };
                        self.out.push(d);
                    }
                    self.meaning(&a.value, None, case);
                }
            }
            ExK::List(v) | ExK::Tuple(v) => for x in v { self.meaning(x, None, case) },
            ExK::Block(v) => for x in v { self.meaning(x, None, None) },
            ExK::If(a, b, c) => { self.meaning(a, None, None); self.meaning(b, rule, case); if let Some(c) = c { self.meaning(c, rule, case) } }
            ExK::Match(x, arms) => { self.meaning(x, None, None); for a in arms { self.meaning(&a.2, rule, None) } }
            ExK::Call(f, a) => { self.meaning(f, None, None); for x in a { self.meaning(&x.value, None, None) } }
            ExK::Field(a, ..) | ExK::Not(a) | ExK::Neg(a) | ExK::Is(a, _) | ExK::Attempt(a) | ExK::Let(_, a) | ExK::Var2(_, a) | ExK::Lambda(_, a) | ExK::Return(Some(a)) => self.meaning(a, None, None),
            ExK::Bin(_, a, b) | ExK::Index(a, b) | ExK::Set(a, b) | ExK::For(_, a, b) | ExK::While(a, b) => { self.meaning(a, None, None); self.meaning(b, None, None) }
            ExK::Comp { item, source, .. } => { self.meaning(item, None, None); self.meaning(source, None, None) }
            _ => {}
        }
    }
    fn unused(&mut self) {
        let d = &self.l.lang.def;
        let mut seen: HashSet<S> = HashSet::new();
        fn refs(p: &Pat, out: &mut Vec<S>) {
            match &p.k {
                PatK::Ref { name, args, .. } => { out.push(name.clone()); args.iter().for_each(|a| refs(a, out)) }
                PatK::Call(_, v) | PatK::Seq(v) | PatK::Alt(v) => v.iter().for_each(|a| refs(a, out)),
                PatK::Opt(x) | PatK::Star(x) | PatK::Plus(x) | PatK::Label(_, x) | PatK::And(x) | PatK::Not(x) | PatK::Without(x, _) | PatK::Else(x, _) => refs(x, out),
                PatK::List { item, sep, .. } => { refs(item, out); refs(sep, out) }
                PatK::Except(a, b) => { refs(a, out); refs(b, out) }
                _ => {}
            }
        }
        let Some(first) = d.rules.first() else { return };
        let mut todo = vec![first.name.clone()];
        while let Some(n) = todo.pop() { if seen.insert(n.clone()) { for r in d.rules.iter().filter(|r| r.name == n) { for c in &r.cases { refs(&c.pat, &mut todo) } } } }
        for r in &d.rules { if !seen.contains(&r.name) && !d.tokens.iter().any(|t| t.name == r.name) { seen.insert(r.name.clone()); self.out.push(Diag::warning(format!("the rule `{}` is not used by any other rule", r.name), Span { end: r.span.start + 5 + r.name.len() as u32, ..r.span })) } }
    }
}
