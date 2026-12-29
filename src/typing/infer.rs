//! Names and types, part 2: expressions, statements and patterns.
use crate::definition::ast::Construct;
use crate::typing::check::*;
use crate::diag::*;
use crate::meaning::interp::{Cx, R, Stop, env, fail};
use crate::typing::typed::*;
use crate::typing::types::{I64, Ty};
use crate::meaning::value::*;
use std::collections::HashMap;
use std::rc::Rc;

type Args = Vec<(Option<S>, N)>;
type Facts = Vec<(VarId, Ty)>;

/// An expression whose value is not wanted.
pub fn no_value(t: Te) -> Te { if matches!(t.ty, Ty::Never) { return t } let s = t.span; te(K::Block(vec![t, te(K::Unit, Ty::Unit, s)]), Ty::Unit, s) }

/// What a function takes: types, names and default values of its parameters, where it is declared,
/// and the function itself if default values have to be looked up there.
#[derive(Clone, Copy, Default)]
struct Takes<'a> { tys: &'a [Ty], names: &'a [S], defaults: &'a [Option<N>], decl: Option<Span>, home: Option<FnId> }

impl<'l> Cx<'l> {
    pub fn check(&mut self, n: &N, want: &Ty) -> R<Te> { let t = self.infer_as(n, Some(want))?; let m = self.meaning(n)?; self.coerce(t, want, Some(&m)) }
    pub fn infer(&mut self, n: &N) -> R<Te> { self.infer_as(n, None) }
    /// Finds the type of a node. `want` is a hint for literals, empty lists and lambdas.
    pub fn infer_as(&mut self, n: &N, want: Option<&Ty>) -> R<Te> {
        let n = self.meaning(n)?;
        if let Some(t) = self.ck.cache.remove(&n.id) { return Ok(t) }
        if self.ck.depth > 2500 { return fail("this is nested too deeply", n.span) }
        self.ck.depth += 1;
        self.at.push((n.span, Some(n.clone())));
        let r = self.infer_node(&n, want);
        self.at.pop();
        self.ck.depth -= 1;
        let t = r?;
        self.ck.node_ty.insert(n.id, t.ty.clone());
        Ok(t)
    }
    /// A yes/no value from any type that the language accepts as a condition.
    pub fn cond(&mut self, n: &N) -> R<Te> {
        let t = self.infer_as(n, Some(&Ty::Bool))?;
        let (s, ty) = (t.span, self.shallow(&t.ty));
        if matches!(ty, Ty::Bool | Ty::Error | Ty::Never) { return Ok(t) }
        let m = self.meaning(n)?;
        match self.lang.conf.truth.clone() {
            Truth::Strict if ty != Ty::Any => self.coerce(t, &Ty::Bool, Some(&m)).map_err(|e| match e { Stop::Fail(mut d) => { d.help_once("a condition has to be true or false"); Stop::Fail(d) } e => e }),
            Truth::Func(f) => {
                self.ck.cache.insert(m.id, t);
                let r = self.call_named(&f, vec![Val::Node(m)], s)?;
                let r = self.node_of(r, s)?;
                self.check(&r, &Ty::Bool)
            }
            _ => Ok(te(K::Truthy(bx(t)), Ty::Bool, s)),
        }
    }

    /// The body of a function or lambda, turned into the value it returns.
    pub fn body(&mut self, b: &N, ret: Ty, declared: bool) -> R<Te> {
        let known = self.shallow(&ret);
        let hint = (declared && !matches!(known, Ty::Unit | Ty::Any)).then(|| ret.clone());
        let t = self.infer_as(b, hint.as_ref())?;
        let returned = self.ck.frames.last().unwrap().returned;
        let s = t.span;
        let tt = self.shallow(&t.ty);
        if tt == Ty::Never { if !returned && !declared { self.unify(&ret, &Ty::Unit); } return Ok(t) }
        let after = |t: Te, k: K, ty: &Ty| Ok(te(K::Block(vec![t, te(k, ty.clone(), s)]), ty.clone(), s));
        let now = self.shallow(&ret);
        if now == Ty::Unit { return after(t, K::Unit, &Ty::Unit) }
        if tt == Ty::Unit && (returned || declared) {
            match now {
                Ty::Any => { let u = te(K::Unit, Ty::Unit, s); return after(t, K::Conv(bx(u)), &Ty::Any) }
                Ty::Opt(_) if !declared => return after(t, K::Nil, &ret),
                _ => {}
            }
            if self.lang.conf.checks.get("missing_return").is_none_or(|c| &**c != "off") {
                let end = Span { start: s.end.saturating_sub(1).max(s.start), ..s };
                let mut d = Diag::error(format!("this function has to give a value of type {}, but it can end without one", self.zonk(&ret)), end).label("the end is reached here");
                if returned { d = d.help("add a `return` for the other cases") }
                if self.lang.conf.checks.get("missing_return").is_some_and(|c| &**c == "warn") { d.level = Level::Warning }
                self.report(d);
            }
            return after(t, K::Unreachable, &ret);
        }
        let n = self.meaning(b)?;
        self.coerce(t, &ret, Some(&n))
    }

    // ----- blocks -----

    /// Functions are visible in the whole block that they are declared in.
    fn hoist(&mut self, items: &[N]) -> R<()> {
        for i in items {
            let wanted = &*i.kind == "Function" || self.lang.conf.everywhere && matches!(&*i.kind, "Let" | "Const");
            if wanted && let Val::Name(x) = i.get("name") && !self.ck.declared.contains_key(&x.id) {
                let t = self.open_type();
                let v = self.declare(x, t, &*i.kind == "Let")?;
                self.ck.vars[v].assigned = true;
            }
        }
        Ok(())
    }
    /// Items in order. Mistakes in one item do not hide mistakes in the next.
    pub fn items(&mut self, list: &[Val], result: Option<N>, want: Option<&Ty>) -> R<(Vec<Te>, Ty)> {
        let mut nodes = vec![];
        for n in list.iter().filter_map(|v| v.node()) { match self.meaning(n) { Ok(m) => nodes.push(m), Err(Stop::Fail(d)) if !self.ck.quiet => self.report(*d), Err(e) => return Err(e) } }
        self.hoist(&nodes)?;
        nodes.extend(result);
        let (mut out, mut ty, mut dead) = (vec![], Ty::Unit, None::<Span>);
        let count = nodes.len();
        for (i, n) in nodes.iter().enumerate() {
            let last = i + 1 == count;
            if let Some(s) = dead.take() && self.ck.optimize == 0 && !self.ck.quiet && !matches!(&*n.kind, "Function" | "Nothing" | "Case" | "Default") && self.lang.conf.checks.get("unreachable_code").is_none_or(|c| &**c != "off") {
                self.report(Diag::warning("this code can never run", n.span).note("because of this", s));
            }
            match self.infer_as(n, if last { want } else { None }) {
                Ok(t) => {
                    let s = self.shallow(&t.ty);
                    if s == Ty::Never { dead = Some(t.span); ty = Ty::Never } else if last && ty != Ty::Never { ty = t.ty.clone() }
                    out.push(t)
                }
                Err(Stop::Fail(d)) if !self.ck.quiet => {
                    self.report(*d);
                    // later uses of the variable are not mistakes
                    if matches!(&*n.kind, "Let" | "Const") && let Val::Name(x) = n.get("name") && !self.ck.declared.contains_key(&x.id) { let _ = self.declare(x, Ty::Error, true); }
                    if last { ty = Ty::Error }
                }
                Err(e) => return Err(e),
            }
        }
        Ok((out, ty))
    }
    /// The common type of two branches. If one of them has no value, neither has the whole.
    fn join(&mut self, a: Te, b: Te, na: &N, nb: &N) -> R<(Te, Te, Ty)> {
        let (x, y) = (self.shallow(&a.ty), self.shallow(&b.ty));
        if x == Ty::Never { return Ok((a, b, y)) }
        if y == Ty::Never { return Ok((a, b, x)) }
        if x == Ty::Unit || y == Ty::Unit { return Ok((a, b, Ty::Unit)) }
        let fits = |s: &mut Self, from: &Ty, to: &Ty| *to == Ty::Any || matches!((to, from), (Ty::Opt(_), t) if !matches!(t, Ty::Opt(_) | Ty::Var(_))) || s.is_subtype(from, to) || s.converts(from, to);
        if fits(self, &y, &x) { let b = self.coerce(b, &x, Some(nb))?; return Ok((a, b, x)) }
        if fits(self, &x, &y) { let a = self.coerce(a, &y, Some(na))?; return Ok((a, b, y)) }
        // classes with a common parent
        let mut p = self.parent_of(&x);
        while let Some(q) = p { if self.is_subtype(&y, &q) { let (a, b) = (self.coerce(a, &q, None)?, self.coerce(b, &q, None)?); return Ok((a, b, q)) } p = self.parent_of(&q) }
        let (sa, sb) = (a.span, b.span);
        match self.coerce(b, &x, Some(nb)) {
            Ok(b) => Ok((a, b, x)),
            Err(Stop::Fail(_)) => { let (x, y) = (self.zonk(&x), self.zonk(&y)); Err(stop(Diag::error(format!("the branches give different types: {x} and {y}"), sa).label(format!("this is {x}")).note(format!("this is {y}"), sb))) }
            Err(e) => Err(e),
        }
    }

    /// What a condition says about variables if it is true, or if it is false.
    fn facts(&mut self, c: &Te, truth: bool, out: &mut Facts) {
        match &c.k {
            K::Un(op, x) if &**op == "Not" => self.facts(x, !truth, out),
            K::And(a, b) if truth => { self.facts(a, true, out); self.facts(b, true, out) }
            K::Or(a, b) if !truth => { self.facts(a, false, out); self.facts(b, false, out) }
            K::IsNil(x) if !truth => if let K::Var(v) = &x.k && let Ty::Opt(t) = self.shallow(&x.ty) { out.push((*v, (*t).clone())) },
            K::Bin(op, a, b) if (&**op == "Ne") == truth && matches!(&**op, "Eq" | "Ne") => if let (K::Var(v), K::Nil) | (K::Nil, K::Var(v)) = (&a.k, &b.k) && let Ty::Opt(t) = self.shallow(&a.ty) { out.push((*v, (*t).clone())) },
            K::IsType(x, t, _) if truth => if let K::Var(v) = &x.k { out.push((*v, t.clone())) },
            _ => {}
        }
    }
    /// A branch in which some variables have a more exact type.
    fn narrowed(&mut self, n: &N, facts: Facts, want: Option<&Ty>) -> R<Te> {
        if facts.is_empty() { return self.infer_as(n, want) }
        let d = self.deep(&Val::Node(n.clone()))?;
        self.push_scope();
        let mut list = vec![];
        for (v, t) in facts {
            let x = self.ck.vars[v].clone();
            if assigns(&d, &x.name) { continue }
            let w = self.new_var(&Name { text: x.name.clone(), span: x.span, mark: 0, id: 0 }, t.clone(), false);
            self.ck.vars[w].used = true; self.ck.vars[w].global = false;
            self.ck.scopes.last_mut().unwrap().push((x.name.clone(), 0, Bind::Var(w), 0));
            self.use_var(v);
            let old = bx(te(K::Var(v), x.ty.clone(), n.span));
            let k = if matches!(self.shallow(&x.ty), Ty::Opt(_)) { K::Unwrap(old, None) } else { K::Conv(old) };
            list.push(te(K::Let(w, Some(bx(te(k, t, n.span)))), Ty::Unit, n.span));
        }
        let r = self.infer_as(n, want);
        self.pop_scope();
        let r = r?;
        let (ty, s) = (r.ty.clone(), r.span);
        list.push(r);
        Ok(te(K::Block(list), ty, s))
    }
    /// Checks the inside of a loop or switch; gives the type of the values that `break` hands out.
    fn in_loop<T>(&mut self, label: &Option<S>, val: Option<Ty>, f: impl FnOnce(&mut Self) -> R<T>) -> R<(T, Option<Ty>)> {
        self.ck.frames.last_mut().unwrap().loops.push(Loop { label: label.clone(), val });
        let r = f(self);
        let l = self.ck.frames.last_mut().unwrap().loops.pop().unwrap();
        Ok((r?, l.val))
    }

    // ----- calls -----

    fn args(&mut self, vals: &[Val], span: Span) -> R<Args> {
        let mut o = vec![];
        for v in vals {
            let Val::Node(n) = v else { return fail("an argument has to be a node", span) };
            let m = self.meaning(n)?;
            match &*m.kind {
                "NamedArg" => { let Val::Node(v) = m.get("value") else { return fail("a named argument needs a value", m.span) }; let v = self.meaning(v)?; o.push((m.get("name").as_text(), v)) }
                "Spread" => return fail("not implemented yet: spreading a list into arguments", m.span),
                _ => o.push((None, m)),
            }
        }
        Ok(o)
    }
    /// A copy of a default value, so that it can be used in several calls.
    fn copy_of(&mut self, n: &N) -> R<N> {
        fn copy(v: &Val) -> Val { match v { Val::Node(n) => Val::Node(Rc::new(Node { kind: n.kind.clone(), core: n.core, parts: n.parts.iter().map(|p| (p.0.clone(), copy(&p.1))).collect(), span: n.span, id: fresh_id(), from: n.from, syntax: n.syntax.clone() })), Val::List(l) => Val::list(l.iter().map(copy).collect()), Val::Name(n) => Val::Name(Name { id: fresh_id(), ..n.clone() }), v => v.clone() } }
        let d = self.deep(&Val::Node(n.clone()))?;
        let Val::Node(n) = copy(&d) else { unreachable!() };
        Ok(n)
    }
    /// Checks arguments against parameters, with names and defaults.
    fn call_args(&mut self, what: &str, args: Args, to: Takes, span: Span) -> R<Vec<Te>> {
        let Takes { tys, names, defaults, decl, home } = to;
        let mut slots: Vec<Option<N>> = vec![None; tys.len()];
        let count = args.len();
        let wrong = |need: usize| {
            let mut d = Diag::error(format!("{what} takes {need} argument{}, but this call has {count}", if need == 1 { "" } else { "s" }), span);
            if let Some(s) = decl.filter(|s| s.file != 0) { d = d.note("declared here", s) }
            stop(d)
        };
        for (i, (n, a)) in args.into_iter().enumerate() {
            let k = match &n { Some(n) => names.iter().position(|x| x == n).ok_or_else(|| stop(Diag::error(format!("{what} has no parameter `{n}`"), a.span)))?, None => i };
            if k >= slots.len() { return Err(wrong(tys.len())) }
            if slots[k].is_some() { return fail(format!("`{}` is given twice", names.get(k).map_or("", |s| s)), a.span) }
            slots[k] = Some(a);
        }
        // lambdas last: the other arguments often say what their parameters are
        let mut order: Vec<usize> = (0..tys.len()).collect();
        order.sort_by_key(|i| slots[*i].as_ref().is_some_and(|n| &*n.kind == "Lambda"));
        let mut done: Vec<Option<Te>> = vec![None; tys.len()];
        // a default value can use the parameters before it, and is looked up where the function is
        order.sort_by_key(|i| slots[*i].is_none());
        for i in order {
            let n = match (slots[i].take(), defaults.get(i).cloned().flatten()) { (Some(n), _) => n, (None, Some(d)) => {
                let d = self.copy_of(&d)?;
                let Some(f) = home else { done[i] = Some(self.check(&d, &tys[i])?); continue };
                let mut scope = vec![];
                for k in 0..i {
                    if !mentions(&Val::Node(d.clone()), &names[k]) { continue }
                    let Some(t) = done[k].take() else { return fail(format!("the default value of `{}` uses `{}`, which has no value yet", names[i], names[k]), d.span) };
                    // the argument is kept in a variable, so that it is calculated once
                    let v = match &t.k { K::Block(b) if matches!(b.as_slice(), [Te { k: K::Let(..), .. }, Te { k: K::Var(_), .. }]) => { let K::Var(v) = b[1].k else { unreachable!() }; done[k] = Some(t); v } _ => {
                        let v = self.new_var(&Name::new(&names[k], t.span), t.ty.clone(), false);
                        self.ck.vars[v].used = true; self.ck.vars[v].global = false;
                        let (ty, s) = (t.ty.clone(), t.span);
                        done[k] = Some(te(K::Block(vec![te(K::Let(v, Some(bx(t))), Ty::Unit, s), te(K::Var(v), ty.clone(), s)]), ty, s));
                        v
                    } };
                    scope.push((names[k].clone(), 0, Bind::Var(v), fresh_id()));
                }
                let scopes = std::mem::replace(&mut self.ck.scopes, vec![vec![], scope]);
                let module = std::mem::replace(&mut self.ck.module, self.ck.funcs[f].module);
                let r = self.check(&d, &tys[i]);
                (self.ck.scopes, self.ck.module) = (scopes, module);
                done[i] = Some(r?);
                continue
            } _ => return Err(wrong(tys.len() - defaults.iter().flatten().count())) };
            done[i] = Some(self.check(&n, &tys[i])?);
        }
        Ok(done.into_iter().map(|d| d.unwrap()).collect())
    }
    fn param_names(&self, f: FnId, skip: usize) -> Vec<S> { self.ck.funcs[f].params.iter().skip(skip).map(|v| self.ck.vars[*v].name.clone()).collect() }
    fn call_fn(&mut self, fs: &[FnId], args: Args, span: Span) -> R<Te> {
        let name = self.ck.funcs[fs[0]].name.clone();
        let f = if fs.len() == 1 { fs[0] } else {
            let ok = |f: &&FnId| { let i = &self.ck.funcs[**f]; args.len() >= i.defaults.iter().filter(|d| d.is_none()).count() && args.len() <= i.params.len() };
            match fs.iter().find(ok) { Some(f) => *f, None => return fail(format!("no version of `{name}` takes {} arguments", args.len()), span) }
        };
        let (t, targs) = self.instance(f)?;
        let Ty::Fn(p, r) = t.clone() else { unreachable!() };
        let (defaults, node) = (self.ck.funcs[f].defaults.clone(), self.ck.funcs[f].node.clone());
        let decl = match node.get("name") { Val::Name(n) => n.span, _ => node.span };
        let names = self.param_names(f, 0);
        // C functions such as `printf` take any number of arguments after the ones they name
        let mut args = args;
        let rest = if matches!(&self.ck.funcs[f].external, Some((_, _, true))) && args.len() > p.len() { args.split_off(p.len()) } else { vec![] };
        let mut a = self.call_args(&format!("`{name}`"), args, Takes { tys: &p, names: &names, defaults: &defaults, decl: Some(decl), home: Some(f) }, span)?;
        for (_, x) in rest {
            let t = self.infer(&x)?;
            let to = match self.zonk(&t.ty) { Ty::Int(b, s) if b < 32 => Ty::Int(32, s || b < 32), Ty::Bool => Ty::Int(32, true), Ty::Float(_) => Ty::Float(64), Ty::Text => Ty::CStr, Ty::Var(_) => self.literal("integer"), t => t };
            if matches!(t.ty, Ty::Var(_)) { self.unify(&t.ty, &to); }
            a.push(if self.zonk(&t.ty) == to { t } else { let s = t.span; te(if to == Ty::CStr { K::Conv(bx(t)) } else { K::Cast(bx(t)) }, to, s) })
        }
        Ok(te(K::Call(bx(te(K::Fn(f, targs), t, span)), a), (*r).clone(), span))
    }
    fn variant(&mut self, a: u32, v: u32, args: Args, span: Span, want: Option<&Ty>) -> R<Te> {
        let adt = self.ck.adts[a as usize].clone();
        let targs: Vec<Ty> = adt.params.iter().map(|_| self.var()).collect();
        let ty = Ty::Adt(a, adt.name.clone(), Rc::new(targs.clone()));
        if let Some(w) = want { self.try_unify(&ty, w); }
        let (name, fs) = &adt.variants[v as usize];
        let tys: Vec<Ty> = fs.iter().map(|f| self.subst(&f.1, &adt.params, &targs)).collect();
        let names: Vec<S> = fs.iter().map(|f| f.0.clone().unwrap_or("".into())).collect();
        let args = self.call_args(&format!("`{name}`"), args, Takes { tys: &tys, names: &names, decl: Some(adt.span), ..Default::default() }, span)?;
        Ok(te(K::Variant(v, args), ty, span))
    }
    /// The object that a method works on, seen as its parent type.
    fn super_object(&mut self, span: Span) -> R<Te> {
        let Some(v) = self.ck.frames.iter().rev().find_map(|f| f.this) else { return fail("this is not inside a method", span) };
        self.use_var(v);
        let t = self.ck.vars[v].ty.clone();
        let Some(p) = self.parent_of(&t) else { return fail(format!("{t} has no parent"), span) };
        Ok(te(K::Conv(bx(te(K::Var(v), t, span))), p, span))
    }
    pub fn ctor_of(&mut self, t: &Ty) -> Option<(FnId, Ty)> { let Ty::Adt(i, ..) = t else { return None }; if let Some(c) = self.ck.adts[*i as usize].ctor { return Some((c, t.clone())) } let p = self.parent_of(t)?; self.ctor_of(&p) }
    /// A constructor with its arguments; the object itself comes first and is not included.
    fn call_ctor(&mut self, f: FnId, at: &Ty, what: &str, args: Args, span: Span) -> R<(Te, Vec<Te>)> {
        let (t, targs) = self.instance(f)?;
        let Ty::Fn(p, _) = t.clone() else { unreachable!() };
        self.unify(&p[0], at);
        let (defaults, decl) = (self.ck.funcs[f].defaults.clone(), self.ck.funcs[f].node.span);
        let names = self.param_names(f, 1);
        let a = self.call_args(what, args, Takes { tys: &p[1..], names: &names, defaults: &defaults[1..], decl: Some(decl), home: Some(f) }, span)?;
        Ok((te(K::Fn(f, targs), t, span), a))
    }
    fn new_object(&mut self, t: &Ty, args: Args, span: Span) -> R<Te> {
        let Ty::Adt(i, ..) = t else { return fail(format!("cannot create {t}"), span) };
        let x = self.ck.adts[*i as usize].clone();
        if x.kind == AdtKind::Interface || x.is_abstract { return fail(format!("`{}` is {}, so it cannot be created", x.name, if x.is_abstract { "abstract" } else { "an interface" }), span) }
        let ctor = self.ctor_of(t);
        let fs = self.all_fields(t);
        if x.kind == AdtKind::Struct || (ctor.is_none() && !args.is_empty()) {
            // without a constructor, arguments fill the fields
            let (names, tys, defaults): (Vec<S>, Vec<Ty>, Vec<Option<N>>) = (fs.iter().map(|f| f.0.clone()).collect(), fs.iter().map(|f| f.1.clone()).collect(), fs.iter().map(|f| f.2.clone()).collect());
            let a = self.call_args(&format!("`{}`", x.name), args, Takes { tys: &tys, names: &names, defaults: &defaults, decl: Some(x.span), home: None }, span)?;
            return Ok(te(K::Record(names.into_iter().zip(a).collect(), None), t.clone(), span));
        }
        let mut fields = vec![];
        for (n, ft, d) in fs { if let Some(d) = d { let d = self.copy_of(&d)?; fields.push((n, self.check(&d, &ft)?)) } }
        let mut all = vec![te(K::Record(fields, None), t.clone(), span)];
        if let Some((f, at)) = ctor { let (c, a) = self.call_ctor(f, &at, &format!("`{}`", x.name), args, span)?; all.push(c); all.extend(a) }
        Ok(te(K::New(all), t.clone(), span))
    }
    fn module_member(&mut self, m: usize, x: &Name, span: Span) -> R<Te> {
        let md = &self.ck.modules[m];
        if md.marks_exports && !md.exported.contains(&x.text) && md.names.contains_key(&x.text) { return fail(format!("`{}` is not exported by `{}`", x.text, md.path), x.span) }
        match md.names.get(&x.text).cloned() {
            Some(Bind::Var(v)) => { self.use_var(v); Ok(te(K::Var(v), self.ck.vars[v].ty.clone(), span)) }
            Some(Bind::Func(f)) => { let (t, a) = self.instance(f[0])?; Ok(te(K::Fn(f[0], a), t, span)) }
            Some(Bind::Variant(a, v)) => self.variant(a, v, vec![], span, None),
            _ => { let mut d = Diag::error(format!("`{}` has no `{}`", md.path, x.text), x.span); if let Some(s) = similar(&x.text, md.names.keys().map(|k| &**k)).first() { d = d.help(format!("did you mean `{s}`?")) } Err(stop(d)) }
        }
    }
    fn call_node(&mut self, n: &N, want: Option<&Ty>) -> R<Te> {
        let span = n.span;
        let Val::Node(c) = n.get("callee") else { return fail("`Call` needs a node for `callee`", span) };
        let c = self.meaning(c)?;
        let args = self.args(n.get("args").items(), span)?;
        match &*c.kind {
            "Var" => {
                let x = self.name_part(&c, "name")?;
                let b = self.find(&x);
                if let Some(b) = &b { self.ck.binds.insert(c.id, b.clone()); }
                match b {
                    Some(Bind::Func(f)) => { let r = self.call_fn(&f, args, span)?; return if self.dynamic() && !matches!(self.shallow(&r.ty), Ty::Unit | Ty::Never) { self.coerce(r, &Ty::Any, None) } else { Ok(r) } }
                    Some(Bind::Variant(a, v)) => return self.variant(a, v, args, span, want),
                    Some(Bind::Class(a)) => { let name = Name::new(&self.ck.adts[a as usize].name.clone(), span); let t = self.type_by_name(&name, vec![], span)?; return self.new_object(&t, args, span) }
                    None if args.len() == 1 && matches!(&*x.text, "Some" | "Ok" | "Err") => {
                        let a = args[0].1.clone();
                        if &*x.text == "Some" { let k = Node::core("Some", vec![("value".into(), Val::Node(a))], span); return self.infer_node(&k, want) }
                        let ok = &*x.text == "Ok";
                        let (t, e) = match want.map(|w| self.shallow(w)) { Some(Ty::Res(t, e)) => ((*t).clone(), (*e).clone()), _ => (self.var(), self.var()) };
                        let v = bx(self.check(&a, if ok { &t } else { &e })?);
                        return Ok(te(if ok { K::Ok(v) } else { K::Err(v) }, Ty::Res(Rc::new(t), Rc::new(e)), span));
                    }
                    _ => {}
                }
            }
            "Super" => {
                let me = self.super_object(span)?;
                let Some((f, at)) = self.ctor_of(&me.ty.clone()) else { return fail(format!("{} has no constructor", me.ty), span) };
                let (c, a) = self.call_ctor(f, &at, "`super`", args, span)?;
                return Ok(te(K::Call(bx(c), std::iter::once(me).chain(a).collect()), Ty::Unit, span));
            }
            "Get" => return self.call_method(&c, args, span, want),
            _ => {}
        }
        let f = self.infer(&c)?;
        self.call_value(f, args, span)
    }
    fn call_method(&mut self, c: &N, args: Args, span: Span, want: Option<&Ty>) -> R<Te> {
        let Val::Node(on) = c.get("object") else { return fail("`Get` needs a node for `object`", span) };
        let on = self.meaning(on)?;
        let x = self.name_part(c, "name")?;
        if &*on.kind == "Var" && let Val::Name(m) = on.get("name") {
            match self.find(m) {
                Some(Bind::Module(i)) => { let t = self.module_member(i, &x, span)?; return if let K::Fn(f, _) = t.k { self.call_fn(&[f], args, span) } else { self.call_value(t, args, span) } }
                Some(Bind::Class(a)) => {
                    if let Some(v) = self.ck.adts[a as usize].variants.iter().position(|v| v.0 == x.text) { return self.variant(a, v as u32, args, span, want) }
                    let key = (format!("#{a}").as_str().into(), x.text.clone());
                    if let Some(f) = self.ck.methods.get(&key).copied() && self.ck.funcs[f].owner.is_some_and(|o| o.1) { return self.call_fn(&[f], args, span) }
                    return fail(format!("`{}` has no static method `{}`", m.text, x.text), x.span);
                }
                _ => {}
            }
        }
        let parent = &*on.kind == "Super";
        let o = if parent { self.super_object(span)? } else { self.infer(&on)? };
        let ot = self.shallow(&o.ty);
        // with the type known, arguments can be checked one by one
        if self.field_type(&ot, &x.text).is_none() && let Some((f, at)) = (match self.find_method(&ot, &x.text) { Some(m) => Some(m), None => self.interface_of(&ot, &x.text) }) {
            if self.ck.funcs[f].owner.is_some_and(|o| o.1) { return fail(format!("`{}` belongs to the type, not to one object", x.text), x.span) }
            let (t, _) = self.method_instance(f, &ot, &at)?;
            let Ty::Fn(p, r) = t else { unreachable!() };
            let (defaults, decl) = (self.ck.funcs[f].defaults.clone(), self.ck.funcs[f].node.span);
            let names = self.param_names(f, 1);
            let a = self.call_args(&format!("`{}`", x.text), args, Takes { tys: &p, names: &names, defaults: defaults.get(1..).unwrap_or(&[]), decl: Some(decl), home: Some(f) }, span)?;
            return Ok(te(K::Method { obj: bx(o), name: x.text, args: a, parent }, (*r).clone(), span));
        }
        let mut v = vec![];
        for (_, a) in args { v.push(if ot == Ty::Any { self.check(&a, &Ty::Any)? } else { self.infer(&a)? }) }
        let r = self.var();
        self.ask(Cons::Member { obj: o.ty.clone(), name: x.text.clone(), args: Some(v.iter().map(|a| a.ty.clone()).collect()), res: r.clone(), span: x.span })?;
        Ok(te(K::Method { obj: bx(o), name: x.text, args: v, parent: false }, r, span))
    }
    fn call_value(&mut self, f: Te, args: Args, span: Span) -> R<Te> {
        match self.shallow(&f.ty) {
            Ty::Fn(p, r) => { let a = self.call_args("this function", args, Takes { tys: &p, ..Default::default() }, span)?; Ok(te(K::Call(bx(f), a), (*r).clone(), span)) }
            Ty::Any => { let mut v = vec![]; for (_, a) in args { v.push(self.check(&a, &Ty::Any)?) } Ok(te(K::Call(bx(f), v), Ty::Any, span)) }
            _ => {
                let mut v = vec![];
                for (_, a) in args { v.push(self.infer(&a)?) }
                let r = self.var();
                self.ask(Cons::Call { f: f.ty.clone(), args: v.iter().map(|a| a.ty.clone()).collect(), res: r.clone(), span: f.span })?;
                Ok(te(K::Call(bx(f), v), r, span))
            }
        }
    }
    fn lambda(&mut self, n: &N, want: Option<&Ty>) -> R<Te> {
        if n.get("async").truthy() { return fail("not implemented yet: `async` functions", n.span) }
        if n.get("generator").truthy() { return fail("not implemented yet: generators", n.span) }
        let (wp, wr) = match want.map(|w| self.shallow(w)) { Some(Ty::Fn(p, r)) => (p.to_vec(), Some((*r).clone())), _ => (vec![], None) };
        self.ck.frame_count += 1;
        let id = self.ck.frame_count;
        let any = matches!(self.lang.conf.mode, Mode::Dynamic | Mode::Gradual);
        let ret = match n.get("result") { Val::None if any => Ty::Any, Val::None => self.var(), t => self.type_val(t, n.span)? };
        let declared = !n.get("result").is_none() || any;
        self.ck.frames.push(Frame { ret: ret.clone(), id, node: Some(n.clone()), ret_declared: declared, ..Frame::top() });
        self.push_scope();
        let r = (|| -> R<_> {
            let (mut ps, mut ts) = (vec![], vec![]);
            for (i, p) in n.get("params").items().iter().enumerate() {
                let Val::Node(p) = p else { return fail("a parameter has to be a `Param` node", n.span) };
                let p = self.meaning(p)?;
                let x = self.name_part(&p, "name")?;
                let t = match p.get("type") { Val::None if any => Ty::Any, Val::None => match wp.get(i) { Some(t) => t.clone(), None => self.var() }, t => self.type_val(t, p.span)? };
                ps.push(self.declare(&x, t.clone(), true)?);
                ts.push(t);
            }
            if let Some(r) = &wr && !declared { let r = self.shallow(r); if r != Ty::Unit { self.unify(&ret, &r); } }
            let Val::Node(b) = n.get("body") else { return fail("a function needs a body", n.span) };
            let t = self.body(b, ret.clone(), declared)?;
            Ok((ps, ts, t))
        })();
        self.pop_scope();
        let f = self.ck.frames.pop().unwrap();
        let (params, ts, body) = r?;
        for c in &f.captures { self.use_var(*c) }
        self.ck.lams.push(Lam { params, body, captures: f.captures, ret: ret.clone() });
        let t = te(K::Lambda(self.ck.lams.len() - 1), fn_ty(ts, ret), n.span);
        Ok(if self.dynamic() { te(K::Conv(bx(t)), Ty::Any, n.span) } else { t })
    }

    // ----- everything else -----

    pub fn infer_node(&mut self, n: &N, want: Option<&Ty>) -> R<Te> {
        let span = n.span;
        if let Some(c) = self.lang.constructs.get(&n.kind).cloned() { return self.construct(&c, n, want) }
        let kind = n.kind.strip_prefix("Core.").unwrap_or(&n.kind).to_string();
        let want_t = want.map(|w| self.shallow(w));
        let part = |p: &str| n.get(p).node().cloned();
        let need = |p: &str| -> R<N> { match n.get(p).node() { Some(x) => Ok(x.clone()), None => fail(format!("`{}` needs a node for `{p}`", n.kind), span) } };
        let nodes = |p: &str| -> R<Vec<N>> { n.get(p).items().iter().map(|x| x.node().cloned().ok_or_else(|| stop(Diag::error(format!("the `{p}` of `{}` have to be nodes", n.kind), span)))).collect() };
        macro_rules! ex { ($p:expr) => {{ let x = need($p)?; self.infer(&x)? }} }
        let unit = |k: K| te(k, Ty::Unit, span);
        Ok(match &*kind {
            "$once" => {
                if let Some(v) = self.ck.once.get(&n.id).copied() { self.use_var(v); return Ok(te(K::Var(v), self.ck.vars[v].ty.clone(), span)) }
                // the first use calculates the value and keeps it
                let t = ex!("value");
                let x = self.name_part(n, "name")?;
                let id = self.new_var(&x, t.ty.clone(), false);
                self.ck.vars[id].used = true; self.ck.vars[id].global = false;
                self.ck.once.insert(n.id, id);
                let ty = t.ty.clone();
                te(K::Block(vec![unit(K::Let(id, Some(bx(t)))), te(K::Var(id), ty.clone(), span)]), ty, span)
            }
            "IntLit" | "FloatLit" => {
                let whole = &*kind == "IntLit";
                let mut ty = match n.get("type") { Val::None => match &want_t { Some(w) if w.is_float() || whole && w.is_int() => w.clone(), _ => self.literal(if whole { "integer" } else { "decimal" }) }, t => self.type_val(t, span)? };
                match n.get("value") {
                    Val::Int(v) if whole && !ty.is_float() => {
                        let v = *v;
                        if ty == Ty::Error { ty = I64 }
                        if let Ty::Int(b, s) = ty && b < 128 && (v >= 1i128 << (b - s as u16) || v < if s { -(1i128 << (b - 1)) } else { 0 }) { return fail(format!("{} is too large for {ty}", if v == i128::MAX { "this number".into() } else { v.to_string() }), span) }
                        te(K::Int(v), ty, span)
                    }
                    Val::Int(v) => te(K::Float(*v as f64), ty, span),
                    Val::Float(f) => { if !ty.is_float() { ty = self.literal("decimal") } te(K::Float(*f), ty, span) }
                    o => return fail(format!("`{kind}` needs a number, but this is {}", o.describe()), span),
                }
            }
            "TextLit" => te(K::Text(n.get("value").as_text().unwrap_or("".into())), Ty::Text, span),
            "CharLit" => te(K::Char(n.get("value").as_text().and_then(|s| s.chars().next()).unwrap_or('\0')), Ty::Char, span),
            "BoolLit" => te(K::Bool(n.get("value").truthy()), Ty::Bool, span),
            "Unit" | "Nothing" => unit(K::Unit),
            "Nil" => {
                if self.dynamic() || want_t == Some(Ty::Any) { return Ok(te(K::Conv(bx(unit(K::Unit))), Ty::Any, span)) }
                let t = match want_t { Some(t @ (Ty::Opt(_) | Ty::Ptr(_))) => t, _ => Ty::Opt(Rc::new(self.var())) };
                te(K::Nil, t, span)
            }
            "Interpolate" => { let mut v = vec![]; for p in nodes("parts")? { v.push(self.infer(&p)?) } te(K::Interp(v), Ty::Text, span) }
            "ListLit" => {
                let item = match &want_t { Some(Ty::List(t)) => (**t).clone(), _ => self.open_type() };
                let (mut v, mut first) = (vec![], None::<Span>);
                for x in nodes("items")? {
                    let x = self.meaning(&x)?;
                    if &*x.kind == "Spread" { let Val::Node(e) = x.get("value") else { continue }; let t = Ty::List(Rc::new(item.clone())); v.push((true, self.check(e, &t)?)); continue }
                    let hint = self.shallow(&item);
                    let t = self.infer_as(&x, Some(&hint).filter(|h| !matches!(h, Ty::Var(_))))?;
                    let (ts, tt) = (t.span, t.ty.clone());
                    match (self.coerce(t, &item, Some(&x)), first) {
                        (Ok(t), _) => { first.get_or_insert(ts); v.push((false, t)) }
                        (Err(Stop::Fail(_)), Some(f)) => { let (a, b) = (self.zonk(&tt), self.zonk(&item)); return Err(stop(Diag::error("the items of a list must have the same type", ts).label(format!("this is {a}")).note(format!("but this is {b}"), f))) }
                        (Err(e), _) => return Err(e),
                    }
                }
                te(K::List(v), Ty::List(Rc::new(item)), span)
            }
            "MapLit" => {
                let (k, v) = match &want_t { Some(Ty::Map(k, v)) => ((**k).clone(), (**v).clone()), _ => (self.open_type(), self.open_type()) };
                let mut o = vec![];
                for e in nodes("entries")? {
                    let e = self.meaning(&e)?;
                    let (Val::Node(a), Val::Node(b)) = (e.get("key"), e.get("value")) else { return fail("the parts of a map have to be `Entry` nodes", e.span) };
                    let a = self.check(a, &k)?;
                    o.push((a, self.check(b, &v)?))
                }
                te(K::Map(o), Ty::Map(Rc::new(k), Rc::new(v)), span)
            }
            "TupleLit" => { let mut v = vec![]; for x in nodes("items")? { v.push(self.infer(&x)?) } if v.is_empty() { return Ok(unit(K::Unit)) } let t = Ty::Tuple(Rc::new(v.iter().map(|x| x.ty.clone()).collect())); te(K::Tuple(v), t, span) }
            "Range" => {
                let (a, b) = (ex!("from"), ex!("to"));
                let t = if self.shallow(&a.ty) == Ty::Any || self.shallow(&b.ty) == Ty::Any { I64 } else { a.ty.clone() };
                let (a, b) = (self.coerce(a, &t, None)?, self.coerce(b, &t, None)?);
                let z = self.shallow(&t);
                if matches!(z, Ty::Var(_)) { let i = self.literal("integer"); self.unify(&z, &i); } else if !z.is_int() && !matches!(z, Ty::Param(_) | Ty::Error) { return fail(format!("a range needs whole numbers, but this is {}", self.zonk(&z)), span) }
                let s = match part("step") { Some(s) => Some(bx(self.check(&s, &t)?)), None => None };
                te(K::Range(bx(a), bx(b), n.get("inclusive").truthy(), s), Ty::Range(Rc::new(t)), span)
            }
            "Var" => {
                let x = self.name_part(n, "name")?;
                let b = self.find(&x);
                if let Some(b) = &b { self.ck.binds.insert(n.id, b.clone()); if let Val::Name(x) = n.get("name") { self.ck.binds.insert(x.id, b.clone()); } }
                match b {
                    Some(Bind::Var(v)) => {
                        if self.ck.vars[v].maybe_empty && self.ck.optimize == 0 { return Err(stop(Diag::error(format!("`{}` has no value yet", x.text), x.span).note("it is declared here without one", self.ck.vars[v].span))) }
                        self.use_var(v);
                        te(K::Var(v), self.ck.vars[v].ty.clone(), span)
                    }
                    Some(Bind::Func(f)) if f.len() > 1 => return fail(format!("`{}` has several versions; call it to choose one", x.text), span),
                    Some(Bind::Func(f)) => { let (t, a) = self.instance(f[0])?; let t = te(K::Fn(f[0], a), t, span); if self.dynamic() { te(K::Conv(bx(t)), Ty::Any, span) } else { t } }
                    Some(Bind::Variant(a, v)) => { if !self.ck.adts[a as usize].variants[v as usize].1.is_empty() { return fail(format!("`{}` needs values, as in `{}(…)`", x.text, x.text), span) } self.variant(a, v, vec![], span, want)? }
                    Some(Bind::Module(_)) => return fail(format!("`{}` is a module; use one of its names, as in `{}.name`", x.text, x.text), span),
                    Some(Bind::Class(c)) => return fail(format!("`{}` is a type, not a value", self.ck.adts[c as usize].name), span),
                    None if &*x.text == "None" => { let k = Node::core("Nil", vec![], span); return self.infer_node(&k, want) }
                    None => return Err(self.unknown_name(&x)),
                }
            }
            "Let" | "Const" => {
                if let Val::Node(p) = n.get("name") && &*p.kind != "Var" { let k = Node::core("LetPattern", vec![("pattern".into(), Val::Node(p.clone())), ("value".into(), n.get("value").clone())], span); return self.infer_node(&k, None) }
                let x = self.name_part(n, "name")?;
                let ty = match n.get("type") { Val::None => None, t => Some(self.type_val(t, span)?) };
                let mutable = &*kind == "Let" && !matches!(n.get("mutable"), Val::Bool(false));
                let v = match (part("value"), &ty) {
                    (Some(v), Some(t)) => Some(self.check(&v, t)?),
                    (Some(v), None) => {
                        let t = self.infer(&v)?;
                        if self.shallow(&t.ty) == Ty::Unit { return fail("this gives no value that could be stored", t.span) }
                        Some(if self.dynamic() { self.coerce(t, &Ty::Any, None)? } else { t })
                    }
                    _ => self.array_sizes(n.get("type"))?.map(|d| te(K::Intrinsic(format!("ling.array:{d}").as_str().into(), vec![]), ty.clone().unwrap(), span)),
                };
                let t = match (ty, &v) { (Some(t), _) => t, (None, Some(v)) => if self.shallow(&v.ty) == Ty::Never { Ty::Error } else { v.ty.clone() }, _ => self.open_type() };
                let id = if n.get("scope").as_text().as_deref() == Some("module") && !self.at_top() {
                    let (s, f) = (std::mem::replace(&mut self.ck.scopes, vec![vec![]]), std::mem::take(&mut self.ck.frames));
                    let r = self.declare(&x, t, mutable);
                    (self.ck.scopes, self.ck.frames) = (s, f);
                    r?
                } else { self.declare(&x, t, mutable)? };
                if v.is_none() { self.ck.vars[id].assigned = true; self.ck.vars[id].maybe_empty = !self.lang.conf.zero_init && !self.dynamic(); }
                if !mutable && let Some(v) = part("value") { self.ck.consts.insert(id, v); }
                unit(K::Let(id, v.map(bx)))
            }
            "LetPattern" => { let v = ex!("value"); let p = need("pattern")?; let ty = v.ty.clone(); let p = self.pattern_of(&p, &ty, &mut HashMap::new())?; unit(K::LetPat(p, bx(v))) }
            "Assign" | "Update" => return self.assign(n, &kind),
            "Global" | "Outer" => { let x = self.name_part(n, "name")?; let Some(b) = self.find(&x) else { return Err(self.unknown_name(&x)) }; self.ck.scopes.last_mut().unwrap().push((x.text.clone(), x.mark, b, x.id)); unit(K::Unit) }
            "And" | "Or" => {
                let (a, b) = (need("left")?, need("right")?);
                let l = self.cond(&a)?;
                let mut f = vec![];
                self.facts(&l, &*kind == "And", &mut f);
                let r = if f.is_empty() { self.cond(&b)? } else { let t = self.narrowed(&b, f, Some(&Ty::Bool))?; self.coerce(t, &Ty::Bool, None)? };
                te(if &*kind == "And" { K::And(bx(l), bx(r)) } else { K::Or(bx(l), bx(r)) }, Ty::Bool, span)
            }
            "Not" => { let v = need("value")?; let t = self.cond(&v)?; te(K::Un("Not".into(), bx(t)), Ty::Bool, span) }
            "Neg" | "BitNot" => {
                let v = need("value")?;
                let t = self.infer_as(&v, want)?;
                if &*kind == "Neg" { match t.k { K::Int(i) => return Ok(te(K::Int(-i), t.ty, span)), K::Float(f) => return Ok(te(K::Float(-f), t.ty, span)), _ => {} } }
                let r = self.var();
                self.ask(Cons::Un { op: kind.as_str().into(), v: t.ty.clone(), res: r.clone(), span })?;
                te(K::Un(kind.as_str().into(), bx(t)), r, span)
            }
            k if Self::is_binary(k) => {
                let (a, b) = (need("left")?, need("right")?);
                let (a, b) = (self.meaning(&a)?, self.meaning(&b)?);
                fn lit(n: &N) -> bool { matches!(&*n.kind, "IntLit" | "FloatLit" | "Nil") || &*n.kind == "Neg" && n.get("value").node().is_some_and(lit) }
                let hint = want.filter(|w| !is_cmp(k) && self.shallow(w).is_num());
                // a literal takes the type of the other side
                let (l, r) = if lit(&a) && !lit(&b) { let r = self.infer_as(&b, hint)?; let t = r.ty.clone(); (self.infer_as(&a, Some(&t))?, r) } else { let l = self.infer_as(&a, hint)?; let t = l.ty.clone(); let r = self.infer_as(&b, if lit(&b) { Some(&t) } else { hint })?; (l, r) };
                let op: S = match n.get("overflow").as_text() { Some(o) => format!("{k}:{o}").as_str().into(), None => k.into() };
                self.binary(&op, l, r, Some((&a, &b)), span)?
            }
            "Block" | "Seq" => {
                let scoped = &*kind == "Block" && !self.lang.conf.function_scope;
                if scoped { self.push_scope() }
                let r = self.items(n.get("items").items(), part("result"), want);
                if scoped { self.pop_scope() }
                let (v, t) = r?;
                te(K::Block(v), t, span)
            }
            "If" => {
                let (c, a) = (need("cond")?, need("then")?);
                let c = self.cond(&c)?;
                let (mut yes, mut no) = (vec![], vec![]);
                self.facts(&c, true, &mut yes); self.facts(&c, false, &mut no);
                let x = self.narrowed(&a, yes, want)?;
                let Some(b) = part("otherwise") else { return Ok(unit(K::If(bx(c), bx(no_value(x)), None))) };
                let y = self.narrowed(&b, no, want)?;
                let (x, y, t) = self.join(x, y, &a, &b)?;
                let (x, y) = if t == Ty::Unit { (no_value(x), no_value(y)) } else { (x, y) };
                te(K::If(bx(c), bx(x), Some(bx(y))), t, span)
            }
            "StaticIf" => {
                let c = need("cond")?;
                let Val::Bool(b) = self.constant(&c)? else { return fail("this condition has to be known while compiling", c.span) };
                match part(if b { "then" } else { "otherwise" }) { Some(x) => self.infer_as(&x, want)?, None => unit(K::Unit) }
            }
            "StaticAssert" => {
                let c = need("cond")?;
                match self.constant(&c)? {
                    Val::Bool(true) => unit(K::Unit),
                    Val::Bool(false) => { let m = match part("message") { Some(m) => { let v = self.constant(&m)?; self.show(&v) } None => "this is not true".into() }; return fail(m, c.span) }
                    _ => return fail("this condition has to be known while compiling", c.span),
                }
            }
            "StaticEval" => { let c = need("value")?; let v = self.constant(&c)?; if v.is_none() { return fail("this has to be known while compiling", c.span) } let k = self.node_of(v, span)?; self.infer_as(&k, want)? }
            "While" | "DoWhile" | "Loop" => {
                let (label, post, c0, b) = (n.get("label").as_text(), &*kind == "DoWhile", part("cond"), need("body")?);
                self.push_scope();
                let r = (|| -> R<_> {
                    let mut c = match &c0 { Some(c) if !post => Some(self.cond(c)?), _ => None };
                    let mut f = vec![];
                    if let Some(c) = &c { self.facts(c, true, &mut f) }
                    let (r, val) = self.in_loop(&label, (&*kind == "Loop").then_some(Ty::Never), |s| {
                        let t = s.narrowed(&b, f, None)?;
                        let st = match n.get("step") { Val::Node(x) => Some(bx(s.infer(x)?)), _ => None };
                        if post { c = Some(s.cond(c0.as_ref().unwrap())?) }
                        Ok((t, st))
                    })?;
                    Ok((c, r, val))
                })();
                self.pop_scope();
                let (c, (body, step), val) = r?;
                let otherwise = match part("otherwise") { Some(o) => Some(bx(self.infer(&o)?)), None => None };
                te(K::Loop { label, cond: c.map(bx), body: bx(body), step, otherwise, post }, val.unwrap_or(Ty::Unit), span)
            }
            "ForEach" => {
                if n.get("async").truthy() { return fail("not implemented yet: `async` loops", span) }
                let label = n.get("label").as_text();
                let src = ex!("source");
                let item = self.var();
                self.ask(Cons::Iter { src: src.ty.clone(), item: item.clone(), span: src.span })?;
                let b = need("body")?;
                self.push_scope();
                let r = (|| -> R<_> {
                    let p = match n.get("name") { Val::Node(p) => { let m = self.meaning(p)?; self.pattern_of(&m, &item, &mut HashMap::new())? } _ => { let x = self.name_part(n, "name")?; TPat::Bind(self.declare(&x, item.clone(), true)?, None) } };
                    Ok((p, self.in_loop(&label, None, |s| s.infer(&b))?.0))
                })();
                self.pop_scope();
                let (pat, body) = r?;
                let otherwise = match part("otherwise") { Some(o) => Some(bx(self.infer(&o)?)), None => None };
                unit(K::ForEach { label, pat, source: bx(src), body: bx(body), otherwise })
            }
            "Break" => {
                let label = n.get("label").as_text();
                let v = match part("value") { Some(v) => Some(self.infer(&v)?), None => None };
                let t = v.as_ref().map_or(Ty::Unit, |v| v.ty.clone());
                let f = self.ck.frames.last_mut().unwrap();
                let Some(l) = f.loops.iter_mut().rev().find(|l| label.is_none() || l.label == label) else { return Err(stop(Diag::error(match &label { Some(l) => format!("there is no loop called `{l}` around this"), None => "this is not inside a loop".into() }, span))) };
                match l.val.clone() { Some(Ty::Never) => l.val = Some(t), Some(o) => if !self.unify(&o, &t) { return Err(self.mismatch(&t, &o, span)) }, None => if v.is_some() { return fail("only a loop without a condition can give a value", span) } }
                te(K::Break(label, v.map(bx)), Ty::Never, span)
            }
            "Continue" => { let label = n.get("label").as_text(); let f = self.ck.frames.last().unwrap(); if !f.loops.iter().any(|l| if label.is_none() { l.label.as_deref() != Some("\0switch") } else { l.label == label }) { return fail("this is not inside a loop", span) } te(K::Continue(label), Ty::Never, span) }
            "Return" => {
                if self.ck.frames.len() < 2 { return fail("this is not inside a function", span) }
                let f = self.ck.frames.last_mut().unwrap();
                let (ret, declared, first) = (f.ret.clone(), f.ret_declared, !f.returned);
                let v = match part("value") {
                    Some(v) => {
                        f.returned = true;
                        Some(self.check(&v, &ret).map_err(|e| match e { Stop::Fail(mut d) if !declared && !first => { d.help_once("all `return`s of a function must give the same type"); Stop::Fail(d) } e => e })?)
                    }
                    None => match self.shallow(&ret) { Ty::Unit => None, Ty::Any => Some(te(K::Conv(bx(unit(K::Unit))), Ty::Any, span)), Ty::Var(_) => { self.unify(&ret, &Ty::Unit); None } t => return fail(format!("this function has to give a value of type {}", self.zonk(&t)), span) },
                };
                te(K::Return(v.map(bx)), Ty::Never, span)
            }
            "Function" => {
                // a function inside another one is a closure with a name
                let x = self.name_part(n, "name")?;
                let get = |p: &str| (S::from(p), n.get(p).clone());
                let l = Node::core("Lambda", vec![get("params"), get("body"), get("result"), get("async"), get("generator")], span);
                if !self.ck.declared.contains_key(&x.id) { self.hoist(std::slice::from_ref(n))? }
                let v = self.ck.declared[&x.id];
                let vt = self.ck.vars[v].ty.clone();
                if !self.dynamic() { let ps: Vec<Ty> = n.get("params").items().iter().map(|_| self.var()).collect(); let r = self.var(); self.unify(&vt, &fn_ty(ps, r)); }
                let t = self.check(&l, &vt)?;
                unit(K::Let(v, Some(bx(t))))
            }
            "Lambda" => return self.lambda(n, want),
            "Call" => return self.call_node(n, want),
            "Print" => { let v = ex!("value"); if self.shallow(&v.ty) == Ty::Unit { return fail("this gives no value that could be printed", v.span) } unit(K::Print(bx(v), !matches!(n.get("newline"), Val::Bool(false)))) }
            "ReadLine" => { let t = te(K::ReadLine, Ty::Opt(Rc::new(Ty::Text)), span); if self.dynamic() { te(K::Conv(bx(t)), Ty::Any, span) } else { t } }
            "Index" => {
                let (o, i) = (ex!("object"), ex!("index"));
                if let (Ty::Tuple(v), K::Int(k)) = (self.shallow(&o.ty), &i.k) { let Some(t) = v.get(*k as usize) else { return fail(format!("this has only {} parts", v.len()), span) }; return Ok(te(K::Field(bx(o), format!("_{k}").as_str().into()), t.clone(), span)) }
                let i = if self.shallow(&o.ty) == Ty::Any { self.coerce(i, &Ty::Any, None)? } else if self.shallow(&i.ty) == Ty::Any && matches!(self.shallow(&o.ty), Ty::List(_) | Ty::Text) { self.coerce(i, &I64, None)? } else { i };
                let r = self.var();
                self.ask(Cons::Index { obj: o.ty.clone(), index: i.ty.clone(), res: r.clone(), span: i.span })?;
                te(K::Index(bx(o), bx(i)), r, span)
            }
            "Slice" => {
                if part("step").is_some() { return fail("not implemented yet: a step in a slice", span) }
                let o = ex!("object");
                let mut b = [None, None];
                for (i, p) in ["from", "to"].iter().enumerate() { if let Some(x) = part(p) { b[i] = Some(bx(self.check(&x, &I64)?)) } }
                let t = self.zonk(&o.ty);
                if !matches!(t, Ty::List(_) | Ty::Text | Ty::Any) { return fail(format!("cannot take a part of {t}"), span) }
                let [a, b] = b;
                te(K::Slice(bx(o), a, b, None), t, span)
            }
            "Length" => {
                let o = ex!("object");
                let t = self.shallow(&o.ty);
                if matches!(t, Ty::Var(_)) { let i = self.var(); self.unify(&t, &Ty::List(Rc::new(i))); }
                else if !matches!(t, Ty::List(_) | Ty::Text | Ty::Any | Ty::Map(..) | Ty::Error) { return fail(format!("{} has no length", self.zonk(&t)), span) }
                let l = te(K::Rt("length".into(), vec![o]), I64, span);
                let i = self.literal("integer");
                if i == I64 { l } else { te(K::Conv(bx(l)), i, span) }
            }
            "Append" | "Contains" => {
                let o = ex!("object");
                let v = need("value")?;
                let t = self.shallow(&o.ty);
                let item = match &t {
                    Ty::List(t) => (**t).clone(),
                    Ty::Any => Ty::Any,
                    Ty::Var(_) => { let i = self.var(); self.unify(&t, &Ty::List(Rc::new(i.clone()))); i }
                    Ty::Range(t) | Ty::Map(t, _) if &*kind == "Contains" => (**t).clone(),
                    Ty::Text if &*kind == "Contains" => Ty::Text,
                    t => return fail(format!("cannot {} {}", if &*kind == "Append" { "add an item to" } else { "search in" }, self.zonk(t)), span),
                };
                let v = self.check(&v, &item)?;
                if &*kind == "Append" { unit(K::Rt("append".into(), vec![o, v])) } else { te(K::Rt("contains".into(), vec![o, v]), Ty::Bool, span) }
            }
            "Get" => {
                let on = need("object")?;
                let on = self.meaning(&on)?;
                let x = self.name_part(n, "name")?;
                if &*on.kind == "Var" && let Val::Name(m) = on.get("name") {
                    match self.find(m) { Some(Bind::Module(i)) => return self.module_member(i, &x, span), Some(Bind::Class(c)) => if let Some(v) = self.ck.adts[c as usize].variants.iter().position(|v| v.0 == x.text) { return self.variant(c, v as u32, vec![], span, want) }, _ => {} }
                }
                let o = self.infer(&on)?;
                let r = self.var();
                self.ask(Cons::Member { obj: o.ty.clone(), name: x.text.clone(), args: None, res: r.clone(), span: x.span })?;
                te(K::Field(bx(o), x.text), r, span)
            }
            "GetSafe" => {
                let o = ex!("object");
                let x = self.name_part(n, "name")?;
                match self.shallow(&o.ty) {
                    Ty::Any => te(K::SafeField(bx(o), x.text), Ty::Any, span),
                    Ty::Opt(t) => {
                        let r = self.var();
                        self.ask(Cons::Member { obj: (*t).clone(), name: x.text.clone(), args: None, res: r.clone(), span: x.span })?;
                        let r = match self.shallow(&r) { t @ Ty::Opt(_) => t, t => Ty::Opt(Rc::new(t)) };
                        te(K::SafeField(bx(o), x.text), r, span)
                    }
                    t => return fail(format!("{} is never empty, so a normal `.` is enough", self.zonk(&t)), span),
                }
            }
            "Struct" | "Enum" | "Class" | "Interface" | "Implement" | "Extend" | "TypeAlias" | "Extern" | "Import" | "Export" => return fail("this can only be declared at the top level", span),
            "RecordLit" => return self.record(n, want),
            "ObjectLit" => {
                if !matches!(self.lang.conf.mode, Mode::Dynamic | Mode::Gradual) { return fail("objects without a type need `mode: dynamic` or `mode: gradual`", span) }
                let mut v = vec![];
                for f in nodes("fields")? {
                    let f = self.meaning(&f)?;
                    let Val::Node(x) = f.get("value") else { return fail("the parts of an object have to be `FieldInit` nodes", f.span) };
                    let k = match f.get("name") { Val::Node(k) => self.check(k, &Ty::Any)?, o => te(K::Conv(bx(te(K::Text(o.as_text().unwrap_or("".into())), Ty::Text, span))), Ty::Any, span) };
                    v.push((k, self.check(x, &Ty::Any)?))
                }
                if part("prototype").is_some() { return fail("not implemented yet: prototypes", span) }
                te(K::Object(v), Ty::Any, span)
            }
            "New" => { let t = self.type_val(n.get("type"), span)?; let args = self.args(n.get("args").items(), span)?; self.new_object(&t, args, span)? }
            "Self" => { let Some(v) = self.ck.frames.iter().rev().find_map(|f| f.this) else { return fail("this is not inside a method", span) }; self.use_var(v); te(K::Var(v), self.ck.vars[v].ty.clone(), span) }
            "Super" => return fail("the parent can only be used to call one of its methods", span),
            "Delete" => { let t = need("target")?; let t = self.meaning(&t)?; if &*t.kind != "Index" { return fail("only an item of a map can be deleted", span) } let (Val::Node(o), Val::Node(k)) = (t.get("object"), t.get("index")) else { return fail("this cannot be deleted", span) }; let o = self.infer(o)?; let kt = match self.shallow(&o.ty) { Ty::Map(k, _) => (*k).clone(), Ty::Any => Ty::Any, t => return fail(format!("cannot delete from {}", self.zonk(&t)), span) }; let k = self.check(k, &kt)?; unit(K::Rt("delete".into(), vec![o, k])) }
            "Some" => { let v = need("value")?; let t = match &want_t { Some(Ty::Opt(t)) => self.check(&v, t)?, _ => self.infer(&v)? }; let ty = Ty::Opt(Rc::new(t.ty.clone())); te(K::Some(bx(t)), ty, span) }
            "IsNil" => {
                let v = ex!("value");
                match self.shallow(&v.ty) { Ty::Opt(_) | Ty::Any | Ty::Error => {} t @ Ty::Var(_) => { let i = self.var(); self.unify(&t, &Ty::Opt(Rc::new(i))); } t => return fail(format!("{} is never empty", self.zonk(&t)), v.span) }
                te(K::IsNil(bx(v)), Ty::Bool, span)
            }
            "Unwrap" => { let v = ex!("value"); let m = n.get("message").as_text(); let t = match self.shallow(&v.ty) { Ty::Opt(t) | Ty::Res(t, _) => (*t).clone(), Ty::Any => Ty::Any, t => return fail(format!("{} is never empty", self.zonk(&t)), v.span) }; te(K::Unwrap(bx(v), m), t, span) }
            "Coalesce" => {
                let v = ex!("value");
                let f = need("fallback")?;
                let t = match self.shallow(&v.ty) { Ty::Opt(t) => (*t).clone(), Ty::Any => Ty::Any, t => return fail(format!("{} is never empty, so the fallback would never be used", self.zonk(&t)), v.span) };
                let f = self.infer_as(&f, Some(&t))?;
                let to = if matches!(self.shallow(&f.ty), Ty::Opt(_)) { v.ty.clone() } else { t };
                let f = self.coerce(f, &to, None)?;
                te(K::Coalesce(bx(v), bx(f)), to, span)
            }
            "Propagate" => {
                let v = ex!("value");
                if self.ck.frames.len() < 2 { return fail("this is not inside a function", span) }
                let ret = self.ck.frames.last().unwrap().ret.clone();
                let open = Rc::new(self.var());
                let (t, need, what) = match self.shallow(&v.ty) {
                    Ty::Res(t, e) => (t, Ty::Res(open, e), "passes an error on, so the function has to give a Result"),
                    Ty::Opt(t) => (t, Ty::Opt(open), "passes an empty value on, so the function has to be able to give one"),
                    _ if self.lang.conf.errors == Errors::Exceptions => return Ok(v),
                    t => return fail(format!("{} cannot hold an error", self.zonk(&t)), v.span),
                };
                if !self.unify(&ret, &need) { return Err(stop(Diag::error(format!("this {what}"), span).label(format!("the function gives {}", self.zonk(&ret))))) }
                self.ck.frames.last_mut().unwrap().returned = true;
                te(K::Propagate(bx(v)), (*t).clone(), span)
            }
            "Match" => return self.match_of(n, want),
            "Switch" => {
                let v = ex!("value");
                let (list, mut cases, mut default) = (nodes("cases")?, vec![], None);
                self.push_scope();
                let r = self.in_loop(&Some("\0switch".into()), None, |s| {
                    for c in &list {
                        let c = s.meaning(c)?;
                        let mut vals = vec![];
                        match &*c.kind { "Case" => for x in c.get("values").items() { let Val::Node(x) = x else { continue }; let t = s.infer_as(x, Some(&v.ty))?; let m = s.meaning(x)?; vals.push(s.coerce(t, &v.ty, Some(&m))?) }, "Default" => default = Some(cases.len()), k => return fail(format!("`{k}` cannot be a branch; use `Case` or `Default`"), c.span) }
                        let Val::Node(b) = c.get("body") else { return fail("a branch needs a body", c.span) };
                        s.push_scope();
                        let b = s.infer(b);
                        s.pop_scope();
                        cases.push((vals, b?));
                    }
                    Ok(())
                });
                self.pop_scope();
                r?;
                unit(K::Switch { value: bx(v), cases, default, fall: n.get("fallthrough").truthy() })
            }
            "Throw" => { self.need_exceptions(span)?; let v = match part("value") { Some(v) => { let t = self.infer(&v)?; self.thrown(&t.ty, span)?; Some(bx(t)) } None => None }; te(K::Throw(v), Ty::Never, span) }
            "Try" => return self.try_of(n, want),
            "Defer" => { let b = need("body")?; let t = self.infer(&b)?; unit(K::Defer(bx(t))) }
            "Panic" => { let m = need("message")?; te(K::Panic(bx(self.check(&m, &Ty::Text)?)), Ty::Never, span) }
            "Assert" => { let c = need("cond")?; let c = self.cond(&c)?; let m = match part("message") { Some(m) => Some(bx(self.check(&m, &Ty::Text)?)), None => None }; unit(K::Assert(bx(c), m)) }
            "Cast" => {
                let v = need("value")?;
                let t = self.type_val(n.get("type"), span)?;
                let x = self.infer(&v)?;
                let (a, b) = (self.zonk(&x.ty), self.zonk(&t));
                if a == b { return Ok(x) }
                let ok = matches!((&a, &b), (Ty::Any | Ty::Param(_) | Ty::Var(_) | Ty::Ptr(_) | Ty::Error, _) | (_, Ty::Any | Ty::Text | Ty::Ptr(_) | Ty::Error) | (Ty::Text, Ty::CStr) | (Ty::Bool | Ty::Char, Ty::Int(..)) | (Ty::Int(..), Ty::Bool | Ty::Char)) || a.is_num() && b.is_num() || self.is_subtype(&a, &b) || self.is_subtype(&b, &a);
                if !ok { return fail(format!("cannot convert {a} to {b}"), span) }
                te(K::Cast(bx(x)), t, span)
            }
            "Annotate" => { let v = need("value")?; let t = self.type_val(n.get("type"), span)?; self.check(&v, &t)? }
            "TypeTest" => {
                let v = ex!("value");
                if let Val::Data { variant, .. } = n.get("type") { return Ok(te(K::IsVariant(bx(v), variant.clone()), Ty::Bool, span)) }
                let t = self.type_val(n.get("type"), span)?;
                let vt = self.zonk(&v.ty);
                if vt != Ty::Any && !self.is_subtype(&t, &vt) { return fail(format!("{vt} can never be {t}"), span) }
                let b = match n.get("bind") { Val::None => None, _ => { let x = self.name_part(n, "bind")?; Some(self.declare(&x, t.clone(), true)?) } };
                te(K::IsType(bx(v), t, b), Ty::Bool, span)
            }
            "SizeOf" => { let t = self.type_val(n.get("type"), span)?; te(K::SizeOf(t), I64, span) }
            "Unreachable" => te(K::Unreachable, Ty::Never, span),
            "Likely" => { let c = need("cond")?; let e = !matches!(n.get("expected"), Val::Bool(false)); te(K::Likely(bx(self.cond(&c)?), e), Ty::Bool, span) }
            "AddressOf" => {
                let t = ex!("value");
                if matches!(t.k, K::Fn(..)) { return Ok(t) }
                let mut o = &t;
                while let K::Field(x, _) = &o.k && matches!(self.shallow(&x.ty), Ty::Adt(i, ..) if self.ck.adts[i as usize].kind == AdtKind::Struct) { o = x }
                match &o.k {
                    // a variable with an address lives in memory of its own, for as long as something points to it
                    K::Var(v) => { let v = *v; let x = &mut self.ck.vars[v]; x.captured = true; x.assigned = true; x.maybe_empty = false }
                    K::Field(x, _) | K::Index(x, _) if !matches!(self.shallow(&x.ty), Ty::Tuple(_) | Ty::Text | Ty::Any) => {}
                    _ => return fail("only variables, fields and items have an address", span),
                }
                let ty = Ty::Ptr(Rc::new(t.ty.clone()));
                te(K::Addr(bx(t)), ty, span)
            }
            "Deref" => {
                let p = ex!("pointer");
                let item = match self.shallow(&p.ty) { Ty::Ptr(t) => (*t).clone(), Ty::Var(_) => { let t = self.var(); self.unify(&p.ty, &Ty::Ptr(Rc::new(t.clone()))); t } t => return fail(format!("this is {t} and not a pointer"), p.span) };
                te(K::Index(bx(p), bx(te(K::Int(0), I64, span))), item, span)
            }
            "PointerAdd" => {
                let (p, c) = (ex!("pointer"), ex!("count"));
                let t = self.shallow(&p.ty);
                if !matches!(t, Ty::Ptr(_)) { return fail(format!("this is {t} and not a pointer"), p.span) }
                let c = self.coerce(c, &I64, None)?;
                te(K::Bin("Add".into(), bx(p), bx(c)), t, span)
            }
            "Alloc" => {
                let t = self.type_val(n.get("type"), span)?;
                let c = match part("count") { Some(c) => self.check(&c, &I64)?, None => te(K::Int(1), I64, span) };
                te(K::Intrinsic("ling.new_memory".into(), vec![c]), Ty::Ptr(Rc::new(t)), span)
            }
            "Free" => { let p = ex!("pointer"); unit(K::Block(vec![p, unit(K::Unit)])) }
            "LlvmIR" | "Intrinsic" => {
                let t = self.type_val(n.get("type"), span)?;
                let mut a = vec![];
                for x in nodes("args")? { a.push(self.infer(&x)?) }
                let text = n.get(if &*kind == "LlvmIR" { "text" } else { "name" }).as_text().unwrap_or("".into());
                te(if &*kind == "LlvmIR" { K::Llvm(text, a) } else { K::Intrinsic(text, a) }, t, span)
            }
            "Param" | "NamedArg" | "Entry" | "Arm" | "Case" | "Default" | "Catch" | "Field" | "Variant" | "Method" | "FieldInit" | "Spread" => return fail(format!("`{kind}` is only a part of another node and has no value of its own"), span),
            "$" | "$tok" => return fail("a hole is left in this quote", span),
            k => return fail(format!("`{k}` cannot be used as a value or a statement"), span),
        })
    }

    // ----- exceptions -----

    fn need_exceptions(&mut self, span: Span) -> R<()> { if self.lang.conf.errors == Errors::Exceptions { Ok(()) } else { Err(stop(Diag::error("this language has no exceptions", span).help("add `behavior { errors: exceptions }` to the language"))) } }
    /// Without type annotations, everything that is thrown has the same type.
    fn exception_type(&mut self) -> Ty {
        if self.dynamic() { return Ty::Any }
        if let Some(t) = &self.ck.exc { return t.clone() }
        let l = std::mem::replace(&mut self.ck.level, 0);
        let v = self.var();
        self.ck.level = l;
        self.ck.exc = Some(v.clone());
        v
    }
    fn thrown(&mut self, t: &Ty, span: Span) -> R<()> {
        let z = self.zonk(t);
        if self.dynamic() || matches!(z, Ty::Adt(..)) { return Ok(()) }
        if !matches!(z, Ty::Int(..) | Ty::Float(_) | Ty::Bool | Ty::Text | Ty::Var(_) | Ty::Error) { return fail(format!("not implemented yet: throwing {z}"), span) }
        let e = self.exception_type();
        if !self.unify(&e, t) { let b = self.zonk(&e); return fail(format!("this throws {z}, but {b} is thrown in other places"), span) }
        Ok(())
    }
    fn try_of(&mut self, n: &N, want: Option<&Ty>) -> R<Te> {
        let span = n.span;
        self.need_exceptions(span)?;
        let Val::Node(bn) = n.get("body") else { return fail("`Try` needs a body", span) };
        let mut body = self.infer_as(bn, want)?;
        let mut ty = body.ty.clone();
        let mut catches: Vec<TCatch> = vec![];
        for c in n.get("catches").items() {
            let Val::Node(c) = c else { continue };
            let c = self.meaning(c)?;
            let Val::Node(cb) = c.get("body") else { return fail("`Catch` needs a body", c.span) };
            let t = match c.get("type") { Val::None => None, t => Some(self.type_val(t, c.span)?) };
            if let Some(t) = &t && !matches!(t, Ty::Adt(..)) { self.thrown(&t.clone(), c.span)? }
            self.push_scope();
            let r = (|| -> R<_> {
                let var = match c.get("name") { Val::None => None, _ => { let x = self.name_part(&c, "name")?; let vt = match &t { Some(t) => t.clone(), None => self.exception_type() }; Some(self.declare(&x, vt, true)?) } };
                let guard = match c.get("guard") { Val::Node(g) => Some(self.cond(g)?), _ => None };
                Ok((var, guard, self.infer_as(cb, want)?))
            })();
            self.pop_scope();
            let (var, guard, b) = r?;
            let (_, b, nt) = self.join(te(K::Unit, ty.clone(), span), b, bn, cb)?;
            ty = nt;
            catches.push(TCatch { var, ty: t, guard, body: b });
        }
        if self.shallow(&ty) == Ty::Unit { body = no_value(body); for c in &mut catches { c.body = no_value(c.body.clone()) } }
        let mut parts = [None, None];
        for (i, p) in ["finally", "otherwise"].iter().enumerate() { if let Val::Node(f) = n.get(p) { parts[i] = Some(bx(self.infer(f)?)) } }
        let [finally, otherwise] = parts;
        Ok(te(K::Try { body: bx(body), catches, finally, otherwise }, ty, span))
    }

    // ----- operators and assignment -----

    pub fn binary(&mut self, op: &str, l: Te, r: Te, nodes: Option<(&N, &N)>, span: Span) -> R<Te> {
        let k = op.split(':').next().unwrap();
        let (a, b) = (self.shallow(&l.ty), self.shallow(&r.ty));
        if a == Ty::Unit { return fail("this gives no value", l.span) }
        if b == Ty::Unit { return fail("this gives no value", r.span) }
        let eq = matches!(k, "Eq" | "Ne" | "Same");
        let own = |c: Option<crate::definition::ast::Conversion>| matches!(c, Some(crate::definition::ast::Conversion::Code(_)));
        let (l, r) = if a == b { (l, r) }
            else if eq && (matches!((&a, &b), (Ty::Opt(_), y) if !matches!(y, Ty::Opt(_) | Ty::Any)) || matches!(b, Ty::Adt(..)) && self.is_subtype(&b, &a)) { let r = self.coerce(r, &a, None)?; (l, r) }
            else if eq && (matches!((&b, &a), (Ty::Opt(_), y) if !matches!(y, Ty::Opt(_) | Ty::Any)) || matches!(a, Ty::Adt(..)) && self.is_subtype(&a, &b)) { (self.coerce(l, &b, None)?, r) }
            else if let Some(n) = nodes && own(self.conversion(&a, &b)) { (self.coerce(l, &b, Some(n.0))?, r) }
            else if let Some(n) = nodes && own(self.conversion(&b, &a)) { let r = self.coerce(r, &a, Some(n.1))?; (l, r) }
            else { (l, r) };
        // in a dynamic language it is the running program that finds out whether an operation makes sense
        let known = |a: &Ty, b: &Ty| a.is_num() && a == b || *a == Ty::Text && *b == Ty::Text && matches!(k, "Add" | "Concat" | "Eq" | "Ne" | "Lt" | "Le" | "Gt" | "Ge") || matches!(a, Ty::Var(_) | Ty::Adt(..)) || matches!(b, Ty::Var(_)) || eq && a == b;
        let (l, r) = if self.lang.conf.mode == crate::definition::conf::Mode::Dynamic && !known(&a, &b) { (self.coerce(l, &Ty::Any, None)?, self.coerce(r, &Ty::Any, None)?) } else { (l, r) };
        let res = self.var();
        self.ask(Cons::Bin { op: k.into(), l: l.ty.clone(), r: r.ty.clone(), res: res.clone(), spans: (l.span, r.span), span })?;
        Ok(te(K::Bin(op.into(), bx(l), bx(r)), res, span))
    }
    /// The sizes in `ArrayType(ArrayType(t, 4), 3)`: `3,4`.
    pub fn array_sizes(&mut self, t: &Val) -> R<Option<String>> {
        let Val::Node(t) = t else { return Ok(None) };
        let t = self.meaning(t)?;
        if &*t.kind != "ArrayType" { return Ok(None) }
        let size = match t.get("size") { Val::Node(n) => { let n = n.clone(); self.constant(&n)? } v => v.clone() };
        let Val::Int(n) = size else { return fail("the size of an array has to be known while compiling", t.span) };
        if !(0..=1 << 40).contains(&n) { return fail("this is not a possible size for an array", t.span) }
        let inner = t.get("item").clone();
        Ok(Some(match self.array_sizes(&inner)? { Some(i) => format!("{n},{i}"), None => n.to_string() }))
    }
    /// Something that can be assigned to.
    fn place(&mut self, n: &N) -> R<Te> {
        let n = self.meaning(n)?;
        if !matches!(&*n.kind, "Var" | "Get" | "Index" | "Deref") { return Err(stop(Diag::error("this cannot be changed", n.span).help("only variables, fields and items can be on the left of an assignment"))) }
        if &*n.kind == "Var" {
            let x = self.name_part(&n, "name")?;
            let v = match self.find(&x) { Some(Bind::Var(v)) => v, Some(_) => return fail(format!("`{}` cannot be changed", x.text), n.span), None => return Err(self.unknown_name(&x)) };
            if !self.ck.vars[v].mutable { let s = self.ck.vars[v].span; return Err(stop(Diag::error(format!("`{}` cannot be changed", x.text), n.span).note("it is declared as fixed here", s))) }
            let used = self.ck.vars[v].used;
            self.use_var(v);
            let y = &mut self.ck.vars[v];
            y.used = used; y.assigned = true; y.maybe_empty = false;
            let ty = y.ty.clone();
            self.ck.binds.insert(n.id, Bind::Var(v));
            self.ck.binds.insert(x.id, Bind::Var(v));
            return Ok(te(K::Var(v), ty, n.span));
        }
        let t = self.infer(&n)?;
        // a struct is a value: changing a part changes the variable that holds it
        let mut o = &t;
        while let K::Field(x, _) | K::Index(x, _) = &o.k {
            match self.shallow(&x.ty) {
                Ty::Text => return fail("a text cannot be changed; make a new one", n.span),
                Ty::Tuple(_) => return fail("a tuple cannot be changed; make a new one", n.span),
                Ty::Adt(i, ..) if self.ck.adts[i as usize].kind != AdtKind::Class => o = x,
                _ => return Ok(t),
            }
        }
        match &o.k {
            K::Var(v) => { let v = *v; let x = &self.ck.vars[v]; if !x.mutable { let (m, s) = (x.name.clone(), x.span); return Err(stop(if &*m == "self" { Diag::error("a method cannot change a struct, because it works on a copy", n.span).help("give back a changed copy, or use a class") } else { Diag::error(format!("`{m}` cannot be changed"), n.span).note("it is declared as fixed here", s) })) } self.ck.vars[v].assigned = true }
            _ => return fail("this is only a temporary value, so changing it would have no effect", n.span),
        }
        Ok(t)
    }
    fn assign(&mut self, n: &N, kind: &str) -> R<Te> {
        let (Val::Node(tn), Val::Node(vn)) = (n.get("target"), n.get("value")) else { return fail(format!("`{kind}` needs nodes for `target` and `value`"), n.span) };
        let tm = self.meaning(tn)?;
        let var = if let Val::Name(x) = tm.get("name") && &*tm.kind == "Var" { match self.find(x) { Some(Bind::Var(v)) => Some(v), _ => None } } else { None };
        if kind == "Assign" && self.lang.conf.declare_by_assign && let Val::Name(x) = tm.get("name") && &*tm.kind == "Var" {
            // the first assignment declares; assignments in a function do not touch outer variables unless they say so
            let me = self.ck.frames.last().unwrap().id;
            let own = var.is_some_and(|v| self.ck.vars[v].owner == me && (self.ck.vars[v].global == self.at_top() || self.ck.frames.len() <= 1) || self.ck.scopes.iter().any(|s| s.iter().any(|e| e.0 == x.text && e.2 == Bind::Var(v) && self.ck.frames.len() > 1)));
            if !own { let k = Node::core("Let", vec![("name".into(), Val::Name(x.clone())), ("value".into(), Val::Node(vn.clone()))], n.span); return self.infer_node(&k, None) }
        }
        if kind == "Assign" {
            // the value is checked first, because it may still use the old one
            let (t, v) = match var {
                Some(v) => { let ty = self.ck.vars[v].ty.clone(); let x = self.check(vn, &ty)?; (self.place(&tm)?, x) }
                None => { let t = self.place(&tm)?; if matches!(&t.k, K::Index(o, _) if matches!(self.shallow(&o.ty), Ty::Adt(..))) { return fail("not implemented yet: assigning to an item of your own type", n.span) } let x = self.check(vn, &t.ty.clone())?; (t, x) }
            };
            return Ok(te(K::Assign(bx(t), bx(v)), Ty::Unit, n.span));
        }
        if let Some(v) = var && self.ck.vars[v].maybe_empty { return fail(format!("`{}` has no value yet", self.ck.vars[v].name), n.span) }
        let t = self.place(&tm)?;
        let op = n.get("op").as_text().unwrap();
        let tt = t.ty.clone();
        let v = self.infer_as(vn, Some(&tt).filter(|t| self.shallow(t).is_num()))?;
        let r = self.binary(&op, t.clone(), v, None, n.span)?;
        let (a, b) = (self.shallow(&r.ty), self.shallow(&tt));
        if a != b && a != Ty::Any && b != Ty::Any && !self.unify(&a, &b) { return Err(self.mismatch(&a, &b, n.span)) }
        let K::Bin(op, _, v) = r.k else { unreachable!() };
        Ok(te(K::Update { target: bx(t), op, value: v, old: n.get("result").as_text().as_deref() == Some("old") }, tt, n.span))
    }
    fn record(&mut self, n: &N, want: Option<&Ty>) -> R<Te> {
        let span = n.span;
        let t = match n.get("type") { Val::None => match want.map(|w| self.shallow(w)) { Some(t @ Ty::Adt(..)) => t, _ => return fail("the type of this record is not known", span) }, t => self.type_val(t, span)? };
        let Ty::Adt(i, name, _) = &t else { return fail(format!("{t} has no fields"), span) };
        let adt = self.ck.adts[*i as usize].clone();
        if !matches!(adt.kind, AdtKind::Struct | AdtKind::Class) { return fail(format!("`{name}` has no fields"), span) }
        let all = self.all_fields(&t);
        let base = match n.get("base") { Val::Node(b) => Some(bx(self.check(b, &t)?)), _ => None };
        let mut given: Vec<(S, Te)> = vec![];
        for f in n.get("fields").items() {
            let Val::Node(f) = f else { continue };
            let f = self.meaning(f)?;
            let x = self.name_part(&f, "name")?;
            let Some(ft) = all.iter().find(|g| g.0 == x.text).map(|g| g.1.clone()) else { let mut d = Diag::error(format!("`{name}` has no field `{}`", x.text), x.span); if let Some(s) = similar(&x.text, all.iter().map(|g| &*g.0)).first() { d = d.help(format!("did you mean `{s}`?")) } return Err(stop(d)) };
            if given.iter().any(|g| g.0 == x.text) { return fail(format!("`{}` is given twice", x.text), x.span) }
            let Val::Node(v) = f.get("value") else { return fail("a field needs a value", f.span) };
            let v = self.check(v, &ft)?;
            given.push((x.text, v));
        }
        for (f, ft, d) in &all {
            if base.is_some() || given.iter().any(|g| g.0 == *f) { continue }
            let Some(d) = d else { return Err(stop(Diag::error(format!("the field `{f}` is missing"), span).note(format!("`{name}` is declared here"), adt.span))) };
            let d = self.copy_of(d)?;
            let v = self.check(&d, ft)?;
            given.push((f.clone(), v))
        }
        Ok(te(K::Record(given, base), t.clone(), span))
    }

    // ----- patterns -----

    /// `seen` holds names that were declared by an earlier option of the same pattern.
    fn pattern_of(&mut self, n: &N, ty: &Ty, seen: &mut HashMap<S, VarId>) -> R<TPat> {
        let n = self.meaning(n)?;
        let span = n.span;
        let t = self.shallow(ty);
        let parts: Vec<N> = n.get("parts").items().iter().filter_map(|x| x.node().cloned()).collect();
        Ok(match &*n.kind {
            "AnyPattern" => TPat::Any,
            "Var" | "BindPattern" => {
                let x = self.name_part(&n, "name")?;
                if &*x.text == "_" { return Ok(TPat::Any) }
                if n.get("inner").is_none() {
                    // the name of a variant without parts is that variant, not a new name
                    if let Some(Bind::Variant(a, v)) = self.find(&x) && (matches!(t, Ty::Var(_)) || matches!(t, Ty::Adt(i, ..) if i == a)) { return self.variant_pattern(a, v, &[], ty, seen, span) }
                    if &*x.text == "None" && matches!(t, Ty::Opt(_)) { return Ok(TPat::Nil) }
                }
                let inner = match n.get("inner") { Val::Node(p) => Some(Box::new(self.pattern_of(p, ty, seen)?)), _ => None };
                if let Some(v) = seen.get(&x.text).copied() { let vt = self.ck.vars[v].ty.clone(); if !self.unify(&vt, ty) { return Err(self.mismatch(ty, &vt, span)) } return Ok(TPat::Bind(v, inner)) }
                let v = self.declare(&x, ty.clone(), true)?;
                seen.insert(x.text, v);
                TPat::Bind(v, inner)
            }
            "ValuePattern" => { let Val::Node(v) = n.get("value") else { return fail("`ValuePattern` needs a node", span) }; TPat::Value(bx(self.check(v, ty)?)) }
            "RangePattern" => { let mut b = [None, None]; for (i, p) in ["from", "to"].iter().enumerate() { if let Val::Node(x) = n.get(p) { b[i] = Some(bx(self.check(x, ty)?)) } } let [a, b] = b; TPat::Range(a, b, n.get("inclusive").truthy()) }
            "TuplePattern" => {
                let ts: Vec<Ty> = match &t {
                    Ty::Any => return fail("not implemented yet: taking dynamic values apart", span),
                    Ty::Tuple(v) if v.len() == parts.len() => v.to_vec(),
                    Ty::Tuple(v) => return fail(format!("this has {} parts, but the value has {}", parts.len(), v.len()), span),
                    _ => { let v: Vec<Ty> = parts.iter().map(|_| self.var()).collect(); if !self.unify(&t, &Ty::Tuple(Rc::new(v.clone()))) { return fail(format!("{} is not a group of {} values", self.zonk(&t), parts.len()), span) } v }
                };
                let mut o = vec![];
                for (p, t) in parts.iter().zip(&ts) { o.push(self.pattern_of(p, t, seen)?) }
                TPat::Tuple(o)
            }
            "ListPattern" => {
                let i = self.var();
                if !self.unify(&t, &Ty::List(Rc::new(i.clone()))) { return fail(format!("{} is not a list", self.zonk(&t)), span) }
                let (mut o, mut rest) = (vec![], None);
                for (k, p) in parts.iter().enumerate() {
                    let p = self.meaning(p)?;
                    if &*p.kind != "RestPattern" { o.push(self.pattern_of(&p, &i, seen)?); continue }
                    rest = Some((k, match p.get("name") { Val::None => None, _ => { let x = self.name_part(&p, "name")?; Some(self.declare(&x, t.clone(), true)?) } }))
                }
                TPat::List(o, rest)
            }
            "RecordPattern" => {
                if !n.get("type").is_none() { let x = self.type_val(n.get("type"), span)?; if !self.unify(&x, &t) { return Err(self.mismatch(&x, &t, span)) } }
                let mut o = vec![];
                for f in n.get("fields").items() {
                    let Val::Node(f) = f else { continue };
                    let f = self.meaning(f)?;
                    let x = self.name_part(&f, "name")?;
                    let t = self.shallow(ty);
                    let Some(ft) = self.field_type(&t, &x.text) else { return fail(format!("{} has no field `{}`", self.zonk(&t), x.text), x.span) };
                    let p = match f.get("pattern") { Val::Node(p) => self.pattern_of(p, &ft, seen)?, _ => TPat::Bind(self.declare(&x, ft, true)?, None) };
                    o.push((x.text, p))
                }
                TPat::Fields(o)
            }
            "VariantPattern" => {
                let x = self.name_part(&n, "name")?;
                if let Some(Bind::Variant(a, v)) = self.find(&x) { return self.variant_pattern(a, v, &parts, ty, seen, span) }
                match (&*x.text, parts.as_slice()) {
                    ("Some", [p]) => { let i = self.var(); if !self.unify(&t, &Ty::Opt(Rc::new(i.clone()))) { return fail(format!("{} is never empty", self.zonk(&t)), span) } TPat::Some(Box::new(self.pattern_of(p, &i, seen)?)) }
                    ("Ok" | "Err", [p]) => {
                        let (a, b) = (self.var(), self.var());
                        if !self.unify(&t, &Ty::Res(Rc::new(a.clone()), Rc::new(b.clone()))) { return fail(format!("{} is not a Result", self.zonk(&t)), span) }
                        if &*x.text == "Ok" { TPat::Ok(Box::new(self.pattern_of(p, &a, seen)?)) } else { TPat::Err(Box::new(self.pattern_of(p, &b, seen)?)) }
                    }
                    _ => { let mut d = Diag::error(format!("there is no variant `{}`", x.text), x.span); if let Some(s) = similar(&x.text, self.ck.adts.iter().flat_map(|a| a.variants.iter().map(|v| &*v.0))).first() { d = d.help(format!("did you mean `{s}`?")) } return Err(stop(d)) }
                }
            }
            "OrPattern" => { let mut o = vec![]; for p in n.get("options").items() { if let Val::Node(p) = p { o.push(self.pattern_of(p, ty, seen)?) } } TPat::Or(o) }
            k => return fail(format!("`{k}` is not a pattern"), span),
        })
    }
    fn variant_pattern(&mut self, a: u32, v: u32, parts: &[N], ty: &Ty, seen: &mut HashMap<S, VarId>, span: Span) -> R<TPat> {
        let adt = self.ck.adts[a as usize].clone();
        let targs: Vec<Ty> = adt.params.iter().map(|_| self.var()).collect();
        let t = Ty::Adt(a, adt.name.clone(), Rc::new(targs.clone()));
        if !self.unify(ty, &t) { return Err(self.mismatch(&t, ty, span)) }
        let (n, fs) = &adt.variants[v as usize];
        if fs.len() != parts.len() { return fail(format!("`{n}` has {} parts, but this pattern has {}", fs.len(), parts.len()), span) }
        let mut o = vec![];
        for (p, f) in parts.iter().zip(fs) { let ft = self.subst(&f.1, &adt.params, &targs); o.push(self.pattern_of(p, &ft, seen)?) }
        Ok(TPat::Variant(v, o))
    }
    fn match_of(&mut self, n: &N, want: Option<&Ty>) -> R<Te> {
        let Val::Node(v) = n.get("value") else { return fail("`Match` needs a node for `value`", n.span) };
        let v = self.infer(v)?;
        let mut arms: Vec<TArm> = vec![];
        let mut ty: Option<(Ty, N)> = None;
        for a in n.get("arms").items() {
            let Val::Node(a) = a else { continue };
            let a = self.meaning(a)?;
            let (Val::Node(p), Val::Node(bn)) = (a.get("pattern"), a.get("body")) else { return fail(format!("`{}` cannot be a case of `Match`; use `Arm`", a.kind), a.span) };
            self.push_scope();
            let r = (|| -> R<_> {
                let p = self.pattern_of(p, &v.ty, &mut HashMap::new())?;
                let g = match a.get("guard") { Val::Node(g) => Some(self.cond(g)?), _ => None };
                let hint = want.cloned().or(ty.as_ref().map(|t| t.0.clone()));
                Ok((p, g, self.infer_as(bn, hint.as_ref())?))
            })();
            self.pop_scope();
            let (pat, guard, mut body) = r?;
            ty = Some(match ty { None => (body.ty.clone(), bn.clone()), Some((t, tn)) => { let (_, b, nt) = self.join(te(K::Unit, t, arms[0].body.span), body, &tn, bn)?; body = b; (nt, tn) } });
            arms.push(TArm { pat, guard, body });
        }
        let t = ty.map_or(Ty::Unit, |t| t.0);
        for a in &mut arms { let b = std::mem::replace(&mut a.body, te(K::Unit, Ty::Unit, n.span)); a.body = if self.shallow(&t) == Ty::Unit { no_value(b) } else { self.coerce(b, &t, None)? } }
        let how = self.lang.conf.checks.get("match_exhaustive").cloned().unwrap_or("error".into());
        if &*how != "off" && !matches!(n.get("exhaustive"), Val::Bool(false)) && self.ck.optimize == 0 {
            let rows: Vec<Vec<TPat>> = arms.iter().filter(|a| a.guard.is_none()).map(|a| vec![a.pat.clone()]).collect();
            let vt = self.zonk(&v.ty);
            if let Some(m) = self.missing(&rows, &[vt], 0) { let mut d = Diag::error("this match does not cover every case", v.span).label(format!("missing: {}", m[0])); if &*how == "warn" { d.level = Level::Warning } self.report(d) }
        }
        Ok(te(K::Match(bx(v), arms), t, n.span))
    }
    /// An example of values that no row of patterns matches.
    fn missing(&mut self, rows: &[Vec<TPat>], tys: &[Ty], depth: usize) -> Option<Vec<String>> {
        let Some(t) = tys.first() else { return if rows.is_empty() { Some(vec![]) } else { None } };
        if depth > 12 { return None }
        let mut open = vec![]; // rows without `or` and named patterns at the front
        for r in rows { let mut q = vec![r[0].clone()]; while let Some(p) = q.pop() { match p { TPat::Or(v) => q.extend(v), TPat::Bind(_, Some(p)) => q.push(*p), p => open.push(std::iter::once(p).chain(r[1..].iter().cloned()).collect::<Vec<_>>()) } } }
        let wild = |p: &TPat| match p { TPat::Any | TPat::Bind(..) => true, TPat::Fields(f) => f.iter().all(|f| matches!(f.1, TPat::Any | TPat::Bind(_, None))), TPat::List(v, Some(_)) => v.is_empty(), _ => false };
        type Get = Box<dyn Fn(&TPat) -> Option<Vec<TPat>>>;
        let one = |p: &TPat| vec![p.clone()];
        let shapes: Vec<(String, Vec<Ty>, Get)> = match t {
            Ty::Adt(i, _, args) if self.ck.adts[*i as usize].kind == AdtKind::Enum => { let a = self.ck.adts[*i as usize].clone(); a.variants.iter().enumerate().map(|(k, (n, fs))| (n.to_string(), fs.iter().map(|f| self.subst(&f.1, &a.params, args)).collect(), Box::new(move |p: &TPat| match p { TPat::Variant(j, v) if *j as usize == k => Some(v.clone()), _ => None }) as Get)).collect() }
            Ty::Bool => [true, false].into_iter().map(|b| (b.to_string(), vec![], Box::new(move |p: &TPat| matches!(p, TPat::Value(v) if matches!(v.k, K::Bool(c) if c == b)).then(Vec::new)) as Get)).collect(),
            Ty::Opt(x) => vec![("Some".into(), vec![(**x).clone()], Box::new(move |p| if let TPat::Some(q) = p { Some(one(q)) } else { None })), ("None".into(), vec![], Box::new(|p| matches!(p, TPat::Nil).then(Vec::new)))],
            Ty::Res(x, y) => vec![("Ok".into(), vec![(**x).clone()], Box::new(move |p| if let TPat::Ok(q) = p { Some(one(q)) } else { None })), ("Err".into(), vec![(**y).clone()], Box::new(move |p| if let TPat::Err(q) = p { Some(one(q)) } else { None }))],
            Ty::Tuple(v) => vec![(String::new(), v.to_vec(), Box::new(|p| if let TPat::Tuple(q) = p { Some(q.clone()) } else { None }))],
            Ty::Unit | Ty::Never | Ty::Error => return None,
            _ => vec![],
        };
        if shapes.is_empty() {
            // numbers, texts and lists: only a pattern that takes everything helps
            let rest: Vec<Vec<TPat>> = open.iter().filter(|r| wild(&r[0])).map(|r| r[1..].to_vec()).collect();
            return self.missing(&rest, &tys[1..], depth + 1).map(|mut m| { m.insert(0, "_".into()); m });
        }
        for (n, fs, get) in shapes {
            let k = fs.len();
            let sub: Vec<Vec<TPat>> = open.iter().filter_map(|r| { let h = if wild(&r[0]) { vec![TPat::Any; k] } else { get(&r[0])? }; Some(h.into_iter().chain(r[1..].iter().cloned()).collect()) }).collect();
            let ts: Vec<Ty> = fs.into_iter().chain(tys[1..].iter().cloned()).collect();
            if let Some(m) = self.missing(&sub, &ts, depth + 1) { let first = if k == 0 && !n.is_empty() { n } else { format!("{n}({})", m[..k].join(", ")) }; return Some(std::iter::once(first).chain(m[k..].iter().cloned()).collect()) }
        }
        None
    }

    // ----- constructs -----

    fn construct(&mut self, c: &Rc<Construct>, n: &N, want: Option<&Ty>) -> R<Te> {
        let v = env(None);
        for (k, x) in &n.parts { v.put(k, x.clone()) }
        let scoped = c.scope.is_some();
        if scoped { self.push_scope() }
        let r = self.construct_in(c, n, want, &v);
        if scoped { self.pop_scope() }
        r
    }
    fn construct_in(&mut self, c: &Rc<Construct>, n: &N, want: Option<&Ty>, v: &crate::meaning::interp::Env) -> R<Te> {
        let value = |r: R<Val>| match r { Ok(x) | Err(Stop::Return(x)) => Ok(x), Err(e) => Err(e) };
        let errors = |s: &Self| s.diags.iter().filter(|d| d.level == Level::Error).count();
        if let Some(s) = &c.scope { value(self.eval(s, v))?; }
        let before = errors(self);
        let ty = match &c.ty { Some(t) => { let x = value(self.eval(t, v))?; Some(self.type_val(&x, n.span)?) } None => None };
        if errors(self) > before { return Ok(te(K::Error, ty.unwrap_or(Ty::Error), n.span)) }
        let outer = self.ck.kept.replace(vec![]);
        let low = value(self.eval(c.lower.as_ref().unwrap(), v));
        let kept = std::mem::replace(&mut self.ck.kept, outer).unwrap_or_default();
        let mut low = self.node_of(low?, n.span)?;
        if self.ck.optimize > 0 { low = self.optimize_node(&low)? }
        if kept.is_empty() { return self.lowered(c, &low, ty, want, n.span) }
        // what `once` keeps is calculated first
        let mut v = vec![];
        for k in kept { let t = self.infer(&k)?; if let K::Block(mut b) = t.k { b.truncate(1); v.extend(b) } }
        let t = self.lowered(c, &low, ty, want, n.span)?;
        let ty = t.ty.clone();
        v.push(t);
        Ok(te(K::Block(v), ty, n.span))
    }
    fn lowered(&mut self, c: &Rc<Construct>, low: &N, ty: Option<Ty>, want: Option<&Ty>, span: Span) -> R<Te> {
        let Some(ty) = ty else { return self.infer_as(low, want) };
        if self.shallow(&ty) == Ty::Unit { let t = self.infer(low)?; return Ok(if self.shallow(&t.ty) == Ty::Never { t } else { no_value(t) }) }
        let _ = span;
        let t = self.infer_as(low, Some(&ty))?;
        self.coerce(t, &ty, None).map_err(|e| match e { Stop::Fail(mut d) => { d.help_once(&format!("this comes from the `lower` part of `{}`", c.name)); Stop::Fail(d) } e => e })
    }
}

/// Whether a piece of a program uses this name.
fn mentions(v: &Val, name: &str) -> bool {
    match v { Val::Node(n) => n.parts.iter().any(|p| mentions(&p.1, name)), Val::List(l) => l.iter().any(|x| mentions(x, name)), Val::Name(n) => &*n.text == name, Val::Text(t) => &**t == name, _ => false }
}
/// Whether a piece of a program assigns to a variable with this name.
fn assigns(v: &Val, name: &str) -> bool {
    match v {
        Val::Node(n) => matches!(&*n.kind, "Assign" | "Update") && n.get("target").node().is_some_and(|t| &*t.kind == "Var" && t.get("name").as_text().as_deref() == Some(name)) || n.parts.iter().any(|p| assigns(&p.1, name)),
        Val::List(l) => l.iter().any(|x| assigns(x, name)),
        _ => false,
    }
}
