//! Rewrite rules, passes and checks from the language definition.
use crate::definition::ast::*;
use crate::diag::*;
use crate::meaning::interp::{Cx, Env, R, Stop, env};
use crate::meaning::value::*;

impl<'l> Cx<'l> {
    /// Applies all `optimize` blocks and passes to a piece of a program.
    pub fn optimize_node(&mut self, n: &N) -> R<N> {
        let Val::Node(mut n) = self.deep(&Val::Node(n.clone()))? else { unreachable!() };
        let lang = self.lang;
        let level = self.ck.optimize;
        for stage in ["early", "middle", "late"] {
            for o in lang.def.optimizes.iter().filter(|o| &*o.stage == stage && o.level <= level && !o.rules.is_empty()) {
                for _ in 0..if &*o.strategy == "once" { 1 } else { 100 } {
                    let v = self.rules_in(o, &Val::Node(n.clone()))?;
                    let Val::Node(m) = v else { unreachable!() };
                    if m.id == n.id { break }
                    n = m;
                }
            }
            for p in lang.def.passes.iter().filter(|p| &*p.stage == stage && p.level <= level) {
                let Val::Node(m) = self.pass_in(p, &Val::Node(n.clone()))? else { unreachable!() };
                n = m;
            }
        }
        Ok(n)
    }
    /// From the inside out: first the parts of a node, then the node itself.
    fn rules_in(&mut self, o: &Optimize, v: &Val) -> R<Val> {
        Ok(match v {
            Val::Node(n) => {
                let mut parts = vec![];
                for (k, p) in &n.parts { parts.push((k.clone(), self.rules_in(o, p)?)) }
                let mut n = self.same_or_new(n, parts);
                // types of changed nodes are still known: a rule keeps the type
                if let Val::Node(old) = v && old.id != n.id && let Some(t) = self.ck.node_ty.get(&old.id).cloned() { self.ck.node_ty.insert(n.id, t); }
                for (i, r) in o.rules.iter().enumerate() {
                    let Some(m) = self.apply(o, i, r, &n)? else { continue };
                    let Val::Node(m) = self.deep(&Val::Node(m))? else { unreachable!() };
                    if m.id != n.id && let Some(t) = self.ck.node_ty.get(&n.id).cloned() { self.ck.node_ty.entry(m.id).or_insert(t); }
                    n = m;
                    break;
                }
                Val::Node(n)
            }
            Val::List(l) => { let mut out = vec![]; let mut same = true; for x in l.iter() { let y = self.rules_in(o, x)?; same &= match (x, &y) { (Val::Node(a), Val::Node(b)) => a.id == b.id, _ => true }; out.push(y) } if same { v.clone() } else { Val::list(out) } }
            v => v.clone(),
        })
    }
    fn apply(&mut self, o: &Optimize, i: usize, r: &Rewrite, n: &N) -> R<Option<N>> {
        // a pattern of several statements can match in the middle of a block
        if let HPat::Quote(q) = &r.from && matches!(&*n.kind, "Block" | "Seq") {
            let p = self.pattern(q)?;
            if &*p.kind == "Seq" {
                let (ps, items) = (p.get("items").items().to_vec(), n.get("items").items().to_vec());
                if ps.is_empty() || ps.len() > items.len() { return Ok(None) }
                for at in 0..=items.len() - ps.len() {
                    let v = env(None);
                    let mut names = vec![];
                    let mut ok = true;
                    for (p, x) in ps.iter().zip(&items[at..]) { if let (Val::Node(p), Val::Node(x)) = (p, x) && !self.match_node(p, x, &v, &mut names)? { ok = false; break } }
                    if !ok || !self.allowed(r, &v)? { continue }
                    let new = self.result(o, i, r, &v, n, items[at].span().unwrap_or(n.span).to(items[at + ps.len() - 1].span().unwrap_or(n.span)))?;
                    let mut all = items[..at].to_vec();
                    if &*new.kind == "Seq" { all.extend(new.get("items").items().iter().cloned()) } else { all.push(Val::Node(new)) }
                    all.extend_from_slice(&items[at + ps.len()..]);
                    return Ok(Some(n.with(|parts| parts.iter_mut().find(|p| &*p.0 == "items").unwrap().1 = Val::list(all))));
                }
                return Ok(None);
            }
        }
        let v = env(None);
        let hit = match &r.from { HPat::Quote(q) => { let p = self.pattern(q)?; self.match_node(&p, n, &v, &mut vec![])? } p => self.match_either(p, n, &v)? };
        if !hit || !self.allowed(r, &v)? { return Ok(None) }
        v.put("call", Val::Node(n.clone()));
        let new = self.result(o, i, r, &v, n, n.span)?;
        if Val::Node(new.clone()).same(&Val::Node(n.clone())) { return Ok(None) }
        Ok(Some(new))
    }
    /// Core patterns: the two sides of `Add`, `Mul` and similar nodes can be swapped.
    fn match_either(&mut self, p: &HPat, n: &N, v: &Env) -> R<bool> {
        if self.matches(p, &Val::Node(n.clone()), v)? { return Ok(true) }
        if !crate::meaning::core::COMMUTES.contains(&&*n.kind) || n.parts.len() < 2 || matches!(&*n.kind, "And" | "Or") { return Ok(false) }
        v.vars.borrow_mut().clear();
        let m = n.with(|p| { let (a, b) = (p[0].1.clone(), p[1].1.clone()); p[0].1 = b; p[1].1 = a });
        self.matches(p, &Val::Node(m), v)
    }
    fn allowed(&mut self, r: &Rewrite, v: &Env) -> R<bool> {
        if let Some(w) = &r.when && !self.run(w, v).map_err(Stop::Fail)?.truthy() { return Ok(false) }
        // what a rule removes or repeats must not have side effects
        if let (HPat::Quote(a), ExK::Quote(b)) = (&r.from, &*r.to.k) {
            let vars: Vec<(S, Val)> = v.vars.borrow().iter().map(|x| (x.0.clone(), x.1.clone())).collect();
            for (n, x) in vars {
                let k = |q: &Quote| q.text.match_indices(&format!("${n}")).filter(|m| !q.text[m.0 + 1 + n.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_')).count();
                if k(a) != k(b) && let Val::Node(x) = &x && !self.is_pure(x)? { return Ok(false) }
            }
        }
        Ok(true)
    }
    fn result(&mut self, o: &Optimize, i: usize, r: &Rewrite, v: &Env, n: &N, span: Span) -> R<N> {
        self.at.push((span, None));
        let x = match &*r.to.k {
            // the new code is read with the same rule as the old
            ExK::Quote(q) => { let hint = match &r.from { HPat::Quote(p) => Some(self.lang.template(p, None)?.rule), _ => None }; self.quote(q, v, hint).and_then(|x| self.meaning(&x)) }
            _ => self.eval(&r.to, v).and_then(|x| self.node_of(x, span)),
        };
        self.at.pop();
        let x = x?;
        let after = match &*r.to.k { ExK::Quote(q) => { let mut t = q.text.to_string(); let mut vars: Vec<(S, String)> = v.vars.borrow().iter().map(|x| (x.0.clone(), self.show(&x.1))).collect(); vars.sort_by_key(|x| std::cmp::Reverse(x.0.len())); for (n, s) in vars { let v = format!("${n}"); let bare = s.chars().all(|c| c.is_alphanumeric() || c == '_'); if !bare { for c in ['(', '[', '.'] { t = t.replace(&format!("{v}{c}"), &format!("({s}){c}")) } } t = t.replace(&v, &s) } t } _ => { let mut s = String::new(); show_node(&x, &mut s, 0); s } };
        let one = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let before = if span.file != 0 { text_of(span) } else { let mut s = String::new(); show_node(n, &mut s, 0); s };
        self.ck.trace.push((span, o.name.clone(), i + 1, one(&before), one(&after)));
        Ok(x)
    }
    fn is_kind(&self, n: &N, kind: &str) -> bool { *n.kind == *kind || self.layers(n).iter().any(|s| *s.kind == *kind) || kind == "Program" && n.syntax.as_ref().is_some_and(|s| s.from.0 == 0) }
    fn pass_in(&mut self, p: &Hook, v: &Val) -> R<Val> {
        Ok(match v {
            Val::Node(n) => {
                let mut parts = vec![];
                for (k, x) in &n.parts { parts.push((k.clone(), self.pass_in(p, x)?)) }
                let n = self.same_or_new(n, parts);
                if !self.is_kind(&n, &p.func.params[0].ty.name) { return Ok(Val::Node(n)) }
                let e = env(None);
                e.put(&p.func.params[0].name, Val::Node(n.clone()));
                self.at.push((n.span, Some(n.clone())));
                let r = match self.eval(&p.func.body, &e) { Ok(r) | Err(Stop::Return(r)) => self.node_of(r, n.span), Err(e) => Err(e) };
                self.at.pop();
                let Val::Node(m) = self.deep(&Val::Node(r?))? else { unreachable!() };
                if m.id != n.id && !Val::Node(m.clone()).same(&Val::Node(n.clone())) {
                    let one = |v: &N| { let mut s = String::new(); show_node(v, &mut s, 0); s.split_whitespace().collect::<Vec<_>>().join(" ") };
                    self.ck.trace.push((n.span, p.func.name.clone(), 0, one(&n), one(&m)));
                }
                Val::Node(m)
            }
            Val::List(l) => { let mut o = vec![]; for x in l.iter() { o.push(self.pass_in(p, x)?) } Val::list(o) }
            v => v.clone(),
        })
    }

    // ----- checks -----

    /// Runs every `check` on the nodes that it asks for.
    pub fn run_checks(&mut self, tree: &N, allow: &[String]) {
        let source = Val::Node(tree.clone());
        let Ok(tree) = self.deep(&Val::Node(tree.clone())) else { return };
        let lang = self.lang;
        for c in &lang.def.checks {
            if c.code.as_ref().is_some_and(|c| allow.iter().any(|a| **a == **c)) { continue }
            let mut hits = vec![];
            let kind = c.func.params[0].ty.name.clone();
            // checks for syntax look at what was written, even where its meaning is something else
            let syntax = kind.contains('.') || lang.g.index.contains_key(&kind) && crate::meaning::core::signature(&kind).is_none() && !lang.constructs.contains_key(&kind);
            if syntax && kind != "Program".into() { Self::written(&source, &kind, &mut hits) } else { self.collect(&tree, &kind, &mut hits, true) }
            for n in hits {
                let e = env(None);
                // a check for a piece of syntax sees the syntax, others see the meaning
                let kind = &c.func.params[0].ty.name;
                let v = if n.kind == *kind { n.clone() } else { self.layers(&n).into_iter().find(|s| s.kind == *kind).unwrap_or(n.clone()) };
                e.put(&c.func.params[0].name, Val::Node(v));
                self.at.push((n.span, Some(n.clone())));
                let k = self.diags.len();
                if let Err(Stop::Fail(d)) = self.eval(&c.func.body, &e) { self.report(*d) }
                self.at.pop();
                if let Some(code) = &c.code { for d in &mut self.diags[k..] { d.code.get_or_insert(code.to_string()); } }
            }
        }
    }
    fn written(v: &Val, kind: &str, out: &mut Vec<N>) {
        match v {
            Val::Node(n) if !n.core => { if *n.kind == *kind || !kind.contains('.') && n.kind.split(['.', ' ']).next() == Some(kind) { out.push(n.clone()) } for (_, p) in &n.parts { Self::written(p, kind, out) } }
            Val::List(l) => for x in l.iter() { Self::written(x, kind, out) },
            _ => {}
        }
    }
    fn collect(&self, v: &Val, kind: &str, out: &mut Vec<N>, top: bool) {
        match v {
            Val::Node(n) => {
                if *n.kind == *kind || kind == "Program" && top || self.layers(n).iter().any(|s| *s.kind == *kind) { out.push(n.clone()) }
                for (_, p) in &n.parts { self.collect(p, kind, out, false) }
            }
            Val::List(l) => for x in l.iter() { self.collect(x, kind, out, false) },
            _ => {}
        }
    }
}
