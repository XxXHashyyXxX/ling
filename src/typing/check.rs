//! Names and types, part 1: what types are, how names are found, and questions about types
//! that can only be answered later.
use crate::definition::ast::{Conversion, TyEx};
pub use crate::definition::conf::*;
use crate::meaning::core;
use crate::diag::*;
use crate::meaning::interp::{Cx, R, Stop, env, fail};
use crate::typing::typed::*;
use crate::typing::types::{self, I64, Ty};
use crate::meaning::value::*;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Bind { Var(VarId), Func(Vec<FnId>), Variant(u32, u32), Module(usize), Class(u32) }
#[derive(Clone, Debug)]
pub enum TyDef { Adt(u32), Alias(Vec<S>, N) }
#[derive(Default, Debug)]
pub struct Module { pub path: S, pub names: HashMap<S, Bind>, pub exported: Vec<S>, pub marks_exports: bool, pub items: Vec<N>, pub ready: bool }
#[derive(Debug)]
pub struct Loop { pub label: Option<S>, pub val: Option<Ty> }
#[derive(Debug)]
pub struct Frame { pub ret: Ty, pub returned: bool, pub captures: Vec<VarId>, pub id: usize, pub loops: Vec<Loop>, pub this: Option<VarId>, pub node: Option<N>, pub ret_declared: bool }
impl Frame { pub fn top() -> Frame { Frame { ret: Ty::Unit, returned: false, captures: vec![], id: 0, loops: vec![], this: None, node: None, ret_declared: true } } }

/// name, hygiene mark, what it stands for, number of the name
pub type Entry = (S, u32, Bind, u32);
pub type Loader = Rc<dyn Fn(&str, &str) -> Option<(S, Option<N>, Vec<Diag>)>>;

#[derive(Default)]
pub struct State {
    /// Unknown types: the answer, once there is one, and the level at which they were made.
    pub tv: Vec<(Option<Ty>, u32)>,
    pub level: u32,
    pub vars: Vec<Var>, pub funcs: Vec<FnInfo>, pub adts: Vec<Adt>, pub lams: Vec<Lam>,
    pub scopes: Vec<Vec<Entry>>,
    pub modules: Vec<Module>,
    pub module: usize,
    pub library: HashMap<S, Bind>,
    pub types: HashMap<S, TyDef>,
    pub params: Vec<(S, Ty)>,
    pub pending: Vec<Cons>,
    pub frames: Vec<Frame>,
    pub frame_count: usize,
    pub declared: HashMap<u32, VarId>,
    pub node_ty: HashMap<u32, Ty>,
    /// Results of `infer` in helper code, waiting for the node to be used.
    pub cache: HashMap<u32, Te>,
    pub once: HashMap<u32, VarId>,
    /// Values that `once` keeps, in the order in which the current construct asked for them.
    pub kept: Option<Vec<N>>,
    pub binds: HashMap<u32, Bind>,
    pub methods: HashMap<(S, S), FnId>,
    pub implemented: Vec<(S, u32)>,
    pub bounds: HashMap<S, Vec<Ty>>,
    pub exc: Option<Ty>,
    pub globals_later: HashMap<S, VarId>,
    pub loader: Option<Loader>,
    pub quiet: bool,
    /// In tests of rules, names that are not declared count as functions without side effects.
    pub assume_pure: bool,
    pub self_ty: Option<Ty>,
    /// Greater than 0 in the second round, when optimizations are applied.
    pub optimize: u32,
    pub trace: Vec<(Span, S, usize, String, String)>,
    pub depth: usize,
    pub pure_fns: HashMap<FnId, bool>,
    pub calls: Vec<Vec<(S, Val)>>,
    pub consts: HashMap<VarId, N>,
}
pub struct Snapshot { tv: Vec<(Option<Ty>, u32)>, pending: usize, scopes: Vec<usize> }

/// The part of a type that methods are attached to.
pub fn head(t: &Ty) -> S {
    match t { Ty::Adt(i, ..) => format!("#{i}").as_str().into(), Ty::List(_) => "list".into(), Ty::Map(..) => "map".into(), Ty::Opt(_) => "option".into(), Ty::Res(..) => "result".into(), Ty::Tuple(_) => "tuple".into(), Ty::Fn(..) => "fn".into(), Ty::Param(p) => p.clone(), t => format!("{t:?}").as_str().into() }
}
pub fn is_cmp(op: &str) -> bool { matches!(op, "Eq" | "Ne" | "Lt" | "Le" | "Gt" | "Ge" | "Same") }

/// What an operator does with two types.
pub enum Op { Is(Ty), Wait, Same, No }

impl Diag { pub fn help_once(&mut self, h: &str) { if !self.helps.iter().any(|x| x == h) { self.helps.push(h.into()) } } }
pub fn stop(d: Diag) -> Stop { Stop::Fail(Box::new(d)) }

impl<'l> Cx<'l> {
    // ----- unknown types -----

    pub fn var(&mut self) -> Ty { self.ck.tv.push((None, self.ck.level)); Ty::Var(self.ck.tv.len() as u32 - 1) }
    pub fn shallow(&self, t: &Ty) -> Ty {
        let mut t = t.clone();
        while let Ty::Var(i) = t { match self.ck.tv.get(i as usize).and_then(|x| x.0.as_ref()) { Some(x) => t = x.clone(), None => break } }
        t
    }
    /// The type with everything known so far filled in.
    pub fn zonk(&self, t: &Ty) -> Ty {
        let t = self.shallow(t);
        t.map(&mut |x| match x { Ty::Var(i) => self.ck.tv.get(*i as usize).and_then(|x| x.0.as_ref()).map(|y| self.zonk(y)), _ => None })
    }
    pub fn snapshot(&self) -> Snapshot { Snapshot { tv: self.ck.tv.clone(), pending: self.ck.pending.len(), scopes: self.ck.scopes.iter().map(|s| s.len()).collect() } }
    pub fn restore(&mut self, s: Snapshot) {
        self.ck.tv = s.tv;
        self.ck.pending.truncate(s.pending);
        self.ck.cache.clear();
        self.ck.scopes.truncate(s.scopes.len());
        for (x, n) in self.ck.scopes.iter_mut().zip(s.scopes) { x.truncate(n) }
    }
    /// Makes two types equal, filling in what is unknown.
    pub fn unify(&mut self, a: &Ty, b: &Ty) -> bool {
        let (a, b) = (self.shallow(a), self.shallow(b));
        match (&a, &b) {
            (Ty::Var(i), Ty::Var(j)) if i == j => true,
            (Ty::Var(i), t) | (t, Ty::Var(i)) => {
                let t = self.zonk(t);
                if t.any(&mut |x| matches!(x, Ty::Var(j) if j == i)) { return false }
                // what becomes part of an outer type can no longer be generic
                let l = self.ck.tv[*i as usize].1;
                let mut inner = vec![];
                t.any(&mut |x| { if let Ty::Var(j) = x { inner.push(*j) } false });
                for j in inner { let e = &mut self.ck.tv[j as usize]; e.1 = e.1.min(l) }
                self.ck.tv[*i as usize].0 = Some(t);
                true
            }
            (Ty::Error, _) | (_, Ty::Error) => true,
            (Ty::List(x), Ty::List(y)) | (Ty::Opt(x), Ty::Opt(y)) | (Ty::Ptr(x), Ty::Ptr(y)) | (Ty::Range(x), Ty::Range(y)) => self.unify(x, y),
            (Ty::Map(k, v), Ty::Map(x, y)) | (Ty::Res(k, v), Ty::Res(x, y)) => self.unify(k, x) && self.unify(v, y),
            (Ty::Tuple(x), Ty::Tuple(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| self.unify(p, q)),
            (Ty::Fn(x, r), Ty::Fn(y, s)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| self.unify(p, q)) && self.unify(r, s),
            (Ty::Adt(i, _, x), Ty::Adt(j, _, y)) => i == j && x.iter().zip(y.iter()).all(|(p, q)| self.unify(p, q)),
            _ => a == b,
        }
    }
    /// Like `unify`, but leaves nothing behind when it fails.
    pub fn try_unify(&mut self, a: &Ty, b: &Ty) -> bool {
        let tv = self.ck.tv.clone();
        let y = self.unify(a, b);
        if !y { self.ck.tv = tv }
        y
    }

    // ----- types by name -----

    pub fn ty_ex(&mut self, t: &TyEx, params: &[(S, Ty)]) -> R<Ty> {
        types::from_ex(t, &mut |t| if t.args.is_empty() { params.iter().rev().find(|p| p.0 == t.name).map(|p| p.1.clone()).or_else(|| self.user_type(&t.name)) } else { None }).map_err(|(m, s)| stop(Diag::error(m, s)))
    }
    /// A type that the language definition gives a name to.
    pub fn user_type(&mut self, n: &str) -> Option<Ty> {
        let u = self.lang.def.user_types.iter().find(|u| &*u.0 == n);
        match u {
            Some(u) if u.1.is_empty() => self.ty_ex(&u.2, &[]).ok(),
            None if self.lang.def.user_types.is_empty() => match n { "Int" => Some(I64), "Float" => Some(Ty::Float(64)), "Bool" => Some(Ty::Bool), "Text" => Some(Ty::Text), _ => None },
            _ => None,
        }
    }
    pub fn named(&self, t: &Ty) -> Option<S> { let s = t.to_string(); (s.starts_with(char::is_alphabetic) && !s.contains(['<', '?', '[', ' '])).then(|| s.as_str().into()) }
    pub fn type_by_name(&mut self, n: &Name, args: Vec<Ty>, span: Span) -> R<Ty> {
        if let Some(p) = self.ck.params.iter().rev().find(|p| p.0 == n.text) { return Ok(p.1.clone()) }
        if &*n.text == "Self" && let Some(t) = &self.ck.self_ty { return Ok(t.clone()) }
        let count = |need: usize| stop(Diag::error(format!("`{}` needs {need} type arguments, but this gives {}", n.text, args.len()), span));
        match self.ck.types.get(&n.text).cloned() {
            Some(TyDef::Adt(i)) => {
                let a = self.ck.adts[i as usize].clone();
                if !args.is_empty() && args.len() != a.params.len() { return Err(count(a.params.len())) }
                let args = if args.is_empty() { a.params.iter().map(|_| self.var()).collect() } else { args };
                return Ok(Ty::Adt(i, a.name, Rc::new(args)));
            }
            Some(TyDef::Alias(ps, node)) => {
                if ps.len() != args.len() { return Err(count(ps.len())) }
                let k = self.ck.params.len();
                self.ck.params.extend(ps.into_iter().zip(args));
                let r = self.type_of_node(&node);
                self.ck.params.truncate(k);
                return r;
            }
            None => {}
        }
        if let Some(u) = self.lang.def.user_types.iter().find(|u| u.0 == n.text) {
            if u.1.len() != args.len() { return Err(count(u.1.len())) }
            let ps: Vec<(S, Ty)> = u.1.iter().cloned().zip(args).collect();
            return self.ty_ex(&u.2, &ps);
        }
        if let Some(t) = self.user_type(&n.text) { return Ok(t) }
        let plain = self.lang.def.user_types.is_empty();
        if plain { match (&*n.text, args.as_slice()) { ("Option", [a]) => return Ok(Ty::Opt(Rc::new(a.clone()))), ("Result", [a, b]) => return Ok(Ty::Res(Rc::new(a.clone()), Rc::new(b.clone()))), _ => {} } }
        let mut all: Vec<String> = self.lang.def.user_types.iter().map(|u| u.0.to_string()).chain(self.ck.types.keys().map(|k| k.to_string())).collect();
        if plain { all.extend(["Int", "Float", "Bool", "Text"].map(String::from)) }
        let mut d = Diag::error(format!("there is no type `{}`", n.text), span);
        if let Some(s) = similar(&n.text, all.iter().map(|s| &**s)).first() { d = d.help(format!("did you mean `{s}`?")) }
        Err(stop(d))
    }
    pub fn type_val(&mut self, v: &Val, span: Span) -> R<Ty> {
        match v {
            // `T` in the library stands for the type parameter of the function that it is in
            Val::Type(t) => Ok(t.map(&mut |x| if let Ty::Param(p) = x && !p.contains('#') { self.ck.params.iter().rev().find(|q| q.0 == *p).map(|q| q.1.clone()) } else { None })),
            Val::Node(n) => self.type_of_node(n),
            Val::Name(n) => self.type_by_name(n, vec![], n.span),
            Val::Text(t) => self.type_by_name(&Name::new(t, span), vec![], span),
            v => fail(format!("a type is needed here, but this is {}", v.describe()), span),
        }
    }
    /// The type that a type node stands for.
    pub fn type_of_node(&mut self, n: &N) -> R<Ty> {
        let n = self.meaning(n)?;
        let one = |s: &mut Self, p: &str| -> R<Rc<Ty>> { Ok(Rc::new(s.type_val(n.get(p), n.span)?)) };
        let many = |s: &mut Self, p: &str| -> R<Vec<Ty>> { n.get(p).items().iter().map(|x| s.type_val(x, n.span)).collect() };
        Ok(match &*n.kind {
            "TypeName" | "Var" => self.type_val(n.get("name"), n.span)?,
            "AppliedType" => {
                let args = many(self, "args")?;
                let base = match n.get("base") { Val::Node(b) => self.meaning(b)?.get("name").clone(), o => o.clone() };
                let name = match base { Val::Name(x) => x, Val::Text(t) | Val::Kind(t) => Name::new(&t, n.span), _ => return fail("this type cannot have arguments", n.span) };
                self.type_by_name(&name, args, n.span)?
            }
            // the size matters only where the array is made; after that it is a list that keeps its length
            "ListType" | "ArrayType" => Ty::List(one(self, "item")?),
            "MapType" => { let k = one(self, "key")?; Ty::Map(k, one(self, "value")?) }
            "TupleType" => { let v = many(self, "items")?; if v.is_empty() { Ty::Unit } else { Ty::Tuple(Rc::new(v)) } }
            "FunctionType" => { let v = many(self, "params")?; Ty::Fn(Rc::new(v), one(self, "result")?) }
            "OptionType" => Ty::Opt(one(self, "inner")?),
            "PointerType" => Ty::Ptr(one(self, "item")?),
            "DynType" => { let v = many(self, "interfaces")?; match v.as_slice() { [t] => t.clone(), _ => return fail("not implemented yet: several interfaces in one type", n.span) } }
            "InferType" => self.var(),
            "AnyType" => Ty::Any,
            "NeverType" => Ty::Never,
            "UnitType" => Ty::Unit,
            "SelfType" => match &self.ck.self_ty { Some(t) => t.clone(), None => return fail("this is not inside a type", n.span) },
            k => return fail(format!("`{k}` is not a type"), n.span),
        })
    }
    pub fn type_node(&self, t: &Ty, span: Span) -> N { Node::core("TypeName", vec![("name".into(), Val::Type(t.clone()))], span) }
    /// A type as a kind of node with parts, for patterns in helper code.
    pub fn type_parts(&self, t: &Ty) -> Option<(&'static str, Vec<(S, Val)>)> {
        let ty = |t: &Rc<Ty>| Val::Type((**t).clone());
        let tys = |v: &[Ty]| Val::list(v.iter().map(|t| Val::Type(t.clone())).collect());
        Some(match t {
            Ty::List(a) => ("ListType", vec![("item".into(), ty(a))]),
            Ty::Opt(a) => ("OptionType", vec![("inner".into(), ty(a))]),
            Ty::Ptr(a) => ("PointerType", vec![("item".into(), ty(a))]),
            Ty::Map(a, b) => ("MapType", vec![("key".into(), ty(a)), ("value".into(), ty(b))]),
            Ty::Tuple(v) => ("TupleType", vec![("items".into(), tys(v))]),
            Ty::Fn(v, r) => ("FunctionType", vec![("params".into(), tys(v)), ("result".into(), ty(r))]),
            Ty::Res(a, b) => ("AppliedType", vec![("base".into(), Val::Kind("Result".into())), ("args".into(), Val::list(vec![ty(a), ty(b)]))]),
            Ty::Adt(_, n, v) if !v.is_empty() => ("AppliedType", vec![("base".into(), Val::Kind(n.clone())), ("args".into(), tys(v))]),
            t => ("TypeName", vec![("name".into(), Val::text(&t.to_string()))]),
        })
    }

    // ----- names -----

    pub fn push_scope(&mut self) { self.ck.scopes.push(vec![]) }
    pub fn pop_scope(&mut self) {
        let s = self.ck.scopes.pop().unwrap();
        let conf = &self.lang.conf;
        if &*conf.unused == "off" || self.ck.quiet || self.ck.optimize > 0 { return }
        for (n, mark, b, _) in s {
            let Bind::Var(v) = b else { continue };
            let x = &self.ck.vars[v];
            if x.used || mark != 0 || x.span.file == 0 || n.starts_with('_') || &*n == "self" { continue }
            let mut d = Diag::warning(format!("`{n}` is never used"), x.span);
            if &*conf.unused == "error" { d.level = Level::Error }
            self.report(d);
        }
    }
    pub fn report(&mut self, d: Diag) { if !self.diags.iter().any(|x| x.span == d.span && x.msg == d.msg) { self.diags.push(d) } }
    /// Code outside of all functions and blocks.
    pub fn at_top(&self) -> bool { self.ck.frames.len() <= 1 && self.ck.scopes.len() <= 1 }
    pub fn new_var(&mut self, n: &Name, ty: Ty, mutable: bool) -> VarId {
        let (global, owner) = (self.at_top(), self.ck.frames.last().map_or(0, |f| f.id));
        self.ck.vars.push(Var { name: n.text.clone(), ty, mutable, global, assigned: false, captured: false, owner, span: n.span, used: false, maybe_empty: false });
        self.ck.vars.len() - 1
    }
    /// Declares a variable. A name that the `scope` part of a construct declared keeps its variable.
    pub fn declare(&mut self, n: &Name, ty: Ty, mutable: bool) -> R<VarId> {
        let conf = &self.lang.conf;
        if let Some(v) = self.ck.declared.get(&n.id).copied() {
            let old = self.ck.vars[v].ty.clone();
            if self.try_unify(&old, &ty) { self.bind(n, Bind::Var(v)); return Ok(v) }
        }
        if n.mark == 0 && n.span.file != 0 {
            let here = self.ck.scopes.last().and_then(|s| s.iter().rev().find(|x| x.0 == n.text && x.1 == 0)).map(|x| x.2.clone());
            if let Some(Bind::Var(o)) = here && !conf.redeclare && self.ck.vars[o].span != n.span && self.ck.vars[o].span.file != 0 {
                let s = self.ck.vars[o].span;
                return Err(stop(Diag::error(format!("`{}` is already declared here", n.text), n.span).note("the first declaration", s).help("choose another name, or assign to it without declaring it again")));
            }
            if &*conf.shadow != "allow" && here.is_none() && self.ck.optimize == 0 && let Some(Bind::Var(o)) = self.find(n) && !(self.ck.vars[o].global && self.at_top()) {
                let mut d = Diag::warning(format!("`{}` hides another variable", n.text), n.span).note("the other one is declared here", self.ck.vars[o].span);
                if &*conf.shadow == "forbid" { d.level = Level::Error }
                self.report(d)
            }
        }
        let later = if self.at_top() && n.mark == 0 && !self.ck.modules[self.ck.module].names.contains_key(&n.text) { self.ck.globals_later.get(&n.text).copied() } else { None };
        let v = match later {
            Some(v) => {
                let old = self.ck.vars[v].ty.clone();
                self.unify(&old, &ty);
                let x = &mut self.ck.vars[v];
                x.ty = ty; x.mutable = mutable; x.span = n.span;
                v
            }
            None => self.new_var(n, ty, mutable),
        };
        self.ck.declared.insert(n.id, v);
        self.bind(n, Bind::Var(v));
        Ok(v)
    }
    pub fn bind(&mut self, n: &Name, b: Bind) {
        if self.ck.scopes.is_empty() { self.push_scope() }
        if self.at_top() && n.mark == 0 { let m = self.ck.module; self.ck.modules[m].names.insert(n.text.clone(), b.clone()); }
        self.ck.scopes.last_mut().unwrap().push((n.text.clone(), n.mark, b, n.id));
    }
    /// What a name stands for. Names from quotes see their own declarations first.
    pub fn find(&self, n: &Name) -> Option<Bind> {
        for mark in if n.mark == 0 { vec![0] } else { vec![n.mark, 0] } {
            for s in self.ck.scopes.iter().rev() { if let Some(x) = s.iter().rev().find(|x| x.0 == n.text && x.1 == mark) { return Some(x.2.clone()) } }
        }
        if let Some(b) = self.ck.modules.get(self.ck.module).and_then(|m| m.names.get(&n.text)) { return Some(b.clone()) }
        if self.ck.frames.len() > 1 && let Some(v) = self.ck.globals_later.get(&n.text) { return Some(Bind::Var(*v)) }
        self.ck.library.get(&n.text).cloned()
    }
    pub fn visible(&self) -> Vec<String> {
        let mut v: Vec<String> = self.ck.scopes.iter().flatten().filter(|x| x.1 == 0).map(|x| x.0.to_string()).collect();
        if let Some(m) = self.ck.modules.get(self.ck.module) { v.extend(m.names.keys().map(|k| k.to_string())) }
        v.extend(self.ck.library.keys().map(|k| k.to_string()));
        v
    }
    /// Notes that a variable is read, and that functions in between have to keep it.
    pub fn use_var(&mut self, v: VarId) {
        self.ck.vars[v].used = true;
        if self.ck.vars[v].global { return }
        let owner = self.ck.vars[v].owner;
        let mut crossed = false;
        for f in self.ck.frames.iter_mut().rev() {
            if f.id == owner { break }
            if !f.captures.contains(&v) { f.captures.push(v) }
            crossed = true;
        }
        if crossed { self.ck.vars[v].captured = true }
    }
    /// Whether a `Var` node stands for something that programs did not declare themselves.
    pub fn is_library(&mut self, n: &N) -> bool {
        let Val::Name(x) = n.get("name") else { return false };
        match self.ck.binds.get(&n.id).cloned().or_else(|| self.find(x)) { Some(Bind::Func(f)) => f.iter().all(|f| self.ck.funcs[*f].library), None => true, _ => false }
    }
    pub fn declaration(&self, n: &Name) -> Val {
        let b = self.ck.binds.get(&n.id).cloned().or_else(|| self.ck.declared.get(&n.id).map(|v| Bind::Var(*v))).or_else(|| self.find(n));
        match b {
            Some(Bind::Func(f)) => Val::Node(self.ck.funcs[f[0]].node.clone()),
            Some(Bind::Var(v)) => { let x = &self.ck.vars[v]; let param = self.ck.funcs.iter().any(|f| f.params.contains(&v)) || self.ck.lams.iter().any(|l| l.params.contains(&v)); Val::Node(Node::core(if param { "Param" } else { "Let" }, vec![("name".into(), Val::Name(Name { text: x.name.clone(), span: x.span, mark: 0, id: 0 }))], x.span)) }
            _ => Val::None,
        }
    }
    pub fn scope_declare(&mut self, v: &Val, ty: bool, span: Span) -> R<()> {
        if ty { return fail("not implemented yet: `declare … as type`", span) }
        match v {
            Val::Name(n) => { let t = self.open_type(); self.declare(n, t, true)?; Ok(()) }
            Val::None => Ok(()),
            _ => fail("`declare` needs a name", span),
        }
    }
    pub fn current_function(&self) -> Val { self.ck.frames.iter().rev().find_map(|f| f.node.clone()).map_or(Val::None, Val::Node) }
    pub fn dynamic(&self) -> bool { self.lang.conf.mode == Mode::Dynamic }
    /// The type of something that has no annotation.
    pub fn open_type(&mut self) -> Ty { if self.dynamic() { Ty::Any } else { self.var() } }

    // ----- operators and conversions -----

    pub fn op_type(&mut self, op: &str, l: &Ty, r: &Ty) -> Op {
        let (l, r) = (self.shallow(l), self.shallow(r));
        let is = |t: Ty| Op::Is(if is_cmp(op) { Ty::Bool } else { t });
        if l == Ty::Error || r == Ty::Error { return is(Ty::Error) }
        if l == Ty::Any || r == Ty::Any { return is(Ty::Any) }
        match (&l, &r) {
            (Ty::Var(_), Ty::Var(_)) => return if l == r { Op::Wait } else { Op::Same },
            (Ty::Var(_), _) | (_, Ty::Var(_)) => return Op::Wait,
            (Ty::Param(_), Ty::Param(_)) if l == r => return Op::Wait,
            (Ty::Param(_), _) | (_, Ty::Param(_)) => return Op::No,
            _ => {}
        }
        if l != r && l.is_num() && r.is_num() {
            if self.converts(&l, &r) { return is(r) }
            if self.converts(&r, &l) { return is(l) }
            if matches!(op, "Shl" | "Shr" | "UShr") && l.is_int() && r.is_int() { return Op::Is(l) }
            return Op::No;
        }
        let same = l == r;
        match op {
            "Eq" | "Ne" | "Same" => if self.try_unify(&l, &r) { Op::Is(Ty::Bool) } else { Op::No },
            "Lt" | "Le" | "Gt" | "Ge" if same && (l.is_num() || matches!(l, Ty::Text | Ty::Char | Ty::Bool)) => Op::Is(Ty::Bool),
            "Lt" | "Le" | "Gt" | "Ge" => Op::No,
            "Add" | "Concat" if same && l == Ty::Text => Op::Is(l),
            "Add" | "Concat" if matches!((&l, &r), (Ty::List(_), Ty::List(_))) => if self.try_unify(&l, &r) { Op::Is(l) } else { Op::No },
            "Add" | "Sub" if matches!(l, Ty::Ptr(_)) && r.is_int() => Op::Is(l),
            "Mul" if l == Ty::Text && r.is_int() => Op::Is(l),
            "BitAnd" | "BitOr" | "BitXor" if same && (l.is_int() || l == Ty::Bool) => Op::Is(l),
            "Shl" | "Shr" | "UShr" if same && l.is_int() => Op::Is(l),
            "Add" | "Sub" | "Mul" | "Div" | "FloorDiv" | "Rem" | "Mod" | "Pow" if same && l.is_num() => Op::Is(l),
            _ => Op::No,
        }
    }
    /// Whether values convert by themselves.
    pub fn converts(&mut self, a: &Ty, b: &Ty) -> bool { matches!(self.conversion(a, b), Some(Conversion::Implicit | Conversion::Code(_))) }
    pub fn conversion(&mut self, a: &Ty, b: &Ty) -> Option<Conversion> {
        let lang = self.lang;
        lang.def.conversions.iter().find(|(x, y, ..)| self.ty_ex(x, &[]).is_ok_and(|p| p == *a) && self.ty_ex(y, &[]).is_ok_and(|q| q == *b)).map(|c| c.2.clone())
    }
    fn mismatch_op(&mut self, op: &str, l: &Ty, r: &Ty, spans: (Span, Span), span: Span) -> Stop {
        let (a, b) = (self.zonk(l), self.zonk(r));
        let m = match op {
            "Add" => format!("cannot add {a} and {b}"), "Mul" => format!("cannot multiply {a} and {b}"), "Concat" => format!("cannot join {a} and {b}"),
            "Sub" => format!("cannot subtract {b} from {a}"), "Div" | "FloorDiv" => format!("cannot divide {a} by {b}"),
            o if is_cmp(o) => format!("cannot compare {a} and {b}"),
            o => format!("`{o}` does not work with {a} and {b}"),
        };
        let mut d = if spans.0.file == 0 || spans.0 == spans.1 { Diag::error(m, span) } else { Diag::error(m, spans.0).label(format!("this is {a}")).note(format!("this is {b}"), spans.1) };
        if a.is_num() && b.is_num() { d = d.help(format!("the language can allow this with `types {{ convert {a} -> {b}: implicit }}`")) }
        stop(d)
    }
    pub fn mismatch(&mut self, got: &Ty, want: &Ty, span: Span) -> Stop {
        let (g, w) = (self.zonk(got), self.zonk(want));
        if g == Ty::Unit { return stop(Diag::error(format!("expected {w}, but this gives no value"), span)) }
        let mut d = Diag::error(format!("expected {w}, but this is {g}"), span).label(format!("this is {g}"));
        if let Ty::Opt(x) = &g && **x == w { d = d.help("this value can be empty; test it first") }
        stop(d)
    }

    // ----- questions that wait for an answer -----

    fn want(&mut self, got: &Ty, want: &Ty, span: Span) -> R<()> { if self.unify(got, want) { Ok(()) } else { Err(self.mismatch(got, want, span)) } }
    /// Tries to answer one question. `Ok(false)` means that more has to be known first.
    pub fn solve(&mut self, c: &Cons) -> R<bool> {
        match c {
            Cons::Bin { op, l, r, res, spans, span } => match self.op_type(op, l, r) {
                Op::Is(t) => { self.want(&t, res, *span)?; Ok(true) }
                Op::Same => { self.unify(l, r); if is_cmp(op) { self.unify(res, &Ty::Bool); } else { self.unify(res, l); } Ok(false) }
                Op::Wait => { if is_cmp(op) { self.unify(res, &Ty::Bool); } Ok(false) }
                Op::No => {
                    let (lt, rt) = (self.shallow(l), self.shallow(r));
                    if let Some(m) = self.operator_method(op, &lt) { return self.solve(&Cons::Member { obj: lt, name: m, args: Some(vec![rt]), res: res.clone(), span: *span }) }
                    Err(self.mismatch_op(op, l, r, *spans, *span))
                }
            },
            Cons::Un { op, v, res, span } => {
                let t = self.shallow(v);
                self.unify(res, &t);
                match (&**op, &t) {
                    (_, Ty::Var(_) | Ty::Param(_)) => Ok(false),
                    (_, Ty::Any | Ty::Error) => Ok(true),
                    ("Neg", t) if t.is_num() => Ok(true),
                    ("BitNot", t) if t.is_int() => Ok(true),
                    (o, t) => fail(format!("cannot {} {}", if o == "Neg" { "negate" } else { "invert the bits of" }, self.zonk(t)), *span),
                }
            }
            Cons::Index { obj, index, res, span } => {
                let o = self.shallow(obj);
                let (key, item) = match &o {
                    Ty::Var(_) | Ty::Param(_) => return Ok(false),
                    Ty::Any | Ty::Error => (None, o.clone()),
                    Ty::List(t) | Ty::Ptr(t) => (Some(I64), (**t).clone()),
                    Ty::Text => (Some(I64), Ty::Text),
                    Ty::Map(k, v) => (Some((**k).clone()), (**v).clone()),
                    Ty::Tuple(_) => return fail("the parts of a tuple have to be chosen with a constant number", *span),
                    t => {
                        if let Some(m) = self.operator_method("Index", t) { return self.solve(&Cons::Member { obj: t.clone(), name: m, args: Some(vec![index.clone()]), res: res.clone(), span: *span }) }
                        return fail(format!("{} has no items that `[…]` could find", self.zonk(t)), *span);
                    }
                };
                if let Some(k) = key && !(k.is_int() && self.shallow(index).is_int()) { self.want(index, &k, *span)? }
                self.want(&item, res, *span)?;
                Ok(true)
            }
            Cons::Iter { src, item, span } => {
                let t = match self.shallow(src) {
                    Ty::Var(_) | Ty::Param(_) => return Ok(false),
                    Ty::List(t) | Ty::Range(t) | Ty::Map(t, _) => (*t).clone(),
                    t @ (Ty::Text | Ty::Any | Ty::Error) => t,
                    t => return fail(format!("cannot loop over {}", self.zonk(&t)), *span),
                };
                self.want(&t, item, *span)?;
                Ok(true)
            }
            Cons::Call { f, args, res, span } => match self.shallow(f) {
                Ty::Var(_) => { let t = fn_ty(args.clone(), res.clone()); self.want(f, &t, *span)?; Ok(true) }
                Ty::Param(_) => Ok(false),
                t @ (Ty::Any | Ty::Error) => { self.unify(res, &t); Ok(true) }
                Ty::Fn(p, r) => {
                    if p.len() != args.len() { return fail(format!("this function takes {} arguments, but this call has {}", p.len(), args.len()), *span) }
                    for (a, b) in args.iter().zip(p.iter()) { self.want(a, b, *span)? }
                    self.want(&r, res, *span)?;
                    Ok(true)
                }
                t => fail(format!("this is {}, not a function, so it cannot be called", self.zonk(&t)), *span),
            },
            Cons::Member { obj, name, args, res, span } => {
                let o = self.shallow(obj);
                if matches!(o, Ty::Var(_)) { return Ok(false) }
                if matches!(o, Ty::Any | Ty::Error) { self.unify(res, &o); return Ok(true) }
                if matches!(o, Ty::Param(_)) && self.interface_of(&o, name).is_none() {
                    // without bounds, the type that is used in the end has to have the member
                    return if self.ck.bounds.contains_key(&head(&o)) { fail(format!("nothing says that {o} has `{name}`"), *span) } else { Ok(false) };
                }
                if let Some(t) = self.field_type(&o, name) {
                    return match args { None => { self.want(&t, res, *span)?; Ok(true) } Some(a) => self.solve(&Cons::Call { f: t, args: a.clone(), res: res.clone(), span: *span }) };
                }
                let Some(Ty::Fn(p, r)) = self.method_type(&o, name)? else {
                    let z = self.zonk(&o);
                    let all = self.member_names(&o);
                    let mut d = Diag::error(format!("{z} has no {} `{name}`", if args.is_some() { "method" } else { "field" }), *span);
                    if let Some(s) = similar(name, all.iter().map(|s| &**s)).first() { d = d.help(format!("did you mean `{s}`?")) } else if !all.is_empty() { d = d.help(format!("it has {}", all.join(", "))) }
                    return Err(stop(d));
                };
                match args {
                    Some(a) => {
                        if p.len() != a.len() { return fail(format!("`{name}` takes {} arguments, but this call has {}", p.len(), a.len()), *span) }
                        for (x, y) in a.iter().zip(p.iter()) { self.want(x, y, *span)? }
                        self.want(&r, res, *span)?;
                    }
                    None => return fail(format!("`{name}` is a method; call it with `(…)`"), *span),
                }
                Ok(true)
            }
        }
    }
    pub fn ask(&mut self, c: Cons) -> R<()> { if !self.solve(&c)? { self.ck.pending.push(c) } Ok(()) }
    fn solve_pending(&mut self, from: usize) -> R<()> {
        loop {
            let v = self.ck.pending.split_off(from);
            let n = v.len();
            let mut left = vec![];
            for c in v { if !self.solve(&c)? { left.push(c) } }
            // answering a question can bring up new ones
            let done = left.len() == n && self.ck.pending.len() == from;
            self.ck.pending.extend(left);
            if done { return Ok(()) }
        }
    }
    /// Solves what can be solved. If one side of an operator is known, the other is taken to be the same.
    pub fn guess(&mut self, from: usize) -> R<()> {
        loop {
            self.solve_pending(from)?;
            let mut hit = false;
            let waiting = self.ck.pending[from..].to_vec();
            for c in &waiting {
                let Cons::Bin { l, r, op, .. } = c else { continue };
                let (a, b) = (self.shallow(l), self.shallow(r));
                let ((Ty::Var(_), t) | (t, Ty::Var(_))) = (&a, &b) else { continue };
                if matches!(t, Ty::Var(_)) || matches!(t, Ty::Adt(..)) && !matches!(&**op, "Eq" | "Ne") { continue }
                hit = self.unify(&a, &b);
                if hit { break }
            }
            if !hit { return Ok(()) }
        }
    }

    // ----- members -----

    pub fn subst(&self, t: &Ty, ps: &[S], args: &[Ty]) -> Ty { t.map(&mut |x| match x { Ty::Param(p) => ps.iter().position(|q| q == p).map(|i| args[i].clone()), _ => None }) }
    pub fn parent_of(&self, t: &Ty) -> Option<Ty> { let Ty::Adt(i, _, args) = t else { return None }; let a = &self.ck.adts[*i as usize]; Some(self.subst(a.parent.as_ref()?, &a.params, args)) }
    pub fn field_type(&mut self, o: &Ty, name: &str) -> Option<Ty> {
        match o {
            Ty::Adt(i, _, args) => {
                let a = &self.ck.adts[*i as usize];
                if let Some(f) = a.fields.iter().find(|f| &*f.0 == name) { return Some(self.subst(&f.1, &a.params, args)) }
                let p = self.parent_of(o)?;
                self.field_type(&p, name)
            }
            Ty::Tuple(v) => name.trim_start_matches('_').parse::<usize>().ok().and_then(|i| v.get(i).cloned()),
            _ => None,
        }
    }
    /// All fields, those of parents first.
    pub fn all_fields(&mut self, t: &Ty) -> Vec<(S, Ty, Option<N>)> {
        let Ty::Adt(i, _, a) = t else { return vec![] };
        let mut v = match self.parent_of(t) { Some(p) => self.all_fields(&p), None => vec![] };
        let x = &self.ck.adts[*i as usize];
        v.extend(x.fields.iter().map(|f| (f.0.clone(), self.subst(&f.1, &x.params, a), f.2.clone())));
        v
    }
    fn member_names(&self, o: &Ty) -> Vec<String> {
        let h = head(o);
        let mut v: Vec<String> = self.ck.methods.keys().filter(|k| k.0 == h).map(|k| k.1.to_string()).collect();
        if let Ty::Adt(i, ..) = o { v.extend(self.ck.adts[*i as usize].fields.iter().map(|f| f.0.to_string())); if let Some(p) = self.parent_of(o) { v.extend(self.member_names(&p)) } }
        v.sort();
        v
    }
    pub fn operator_method(&mut self, op: &str, t: &Ty) -> Option<S> {
        let mut names = self.lang.conf.operators.get(op).cloned().unwrap_or_default();
        if names.is_empty() && op == "Ne" { names = self.lang.conf.operators.get("Eq").cloned().unwrap_or_default() }
        names.into_iter().find(|m| self.find_method(t, m).is_some())
    }
    /// The function that a method name stands for, and the type in which it was found.
    pub fn find_method(&mut self, o: &Ty, name: &str) -> Option<(FnId, Ty)> {
        let key = |h: S| (h, S::from(name));
        if let Some(f) = self.ck.methods.get(&key(head(o))) { return Some((*f, o.clone())) }
        if let Some(p) = self.parent_of(o) && let Some(r) = self.find_method(&p, name) { return Some(r) }
        // default methods of interfaces that the type implements
        let h = head(o);
        for (t, i) in self.ck.implemented.clone() { if t == h && let Some(f) = self.ck.methods.get(&key(format!("#{i}").as_str().into())).copied() && !self.ck.funcs[f].is_abstract { return Some((f, o.clone())) } }
        None
    }
    pub fn interface_of(&mut self, o: &Ty, name: &str) -> Option<(FnId, Ty)> {
        for b in self.ck.bounds.get(&head(o)).cloned().unwrap_or_default() { if let Some(r) = self.find_method(&b, name) { return Some(r) } }
        None
    }
    /// The type of a method without its receiver.
    fn method_type(&mut self, o: &Ty, name: &str) -> R<Option<Ty>> {
        let Some((f, at)) = (match self.find_method(o, name) { Some(x) => Some(x), None => self.interface_of(o, name) }) else { return Ok(None) };
        Ok(Some(self.method_instance(f, o, &at)?.0))
    }
    /// A fresh copy of a method for one receiver: its type, and its type arguments.
    pub fn method_instance(&mut self, f: FnId, o: &Ty, at: &Ty) -> R<(Ty, Vec<Ty>)> {
        let me: Option<S> = match self.ck.funcs[f].owner { Some((i, _)) if self.ck.adts[i as usize].kind == AdtKind::Interface => Some(format!("Self#{i}").as_str().into()), _ => None };
        let (t, args) = self.instance(f)?;
        let Ty::Fn(p, r) = t else { unreachable!() };
        if let Some(first) = p.first() {
            // `Self` in an interface is the type that implements it
            self.unify(first, if me.is_some() { o } else { at });
        }
        Ok((fn_ty(p.get(1..).unwrap_or(&[]).to_vec(), (*r).clone()), args))
    }

    // ----- functions -----

    /// A fresh copy of the type of a function.
    pub fn instance(&mut self, f: FnId) -> R<(Ty, Vec<Ty>)> {
        self.ensure(f)?;
        let i = &self.ck.funcs[f];
        let (sch, p, r) = (i.scheme.clone(), i.ptys.clone(), i.ret.clone());
        if i.stage != Stage::Done { return Ok((fn_ty(p, r), sch.params.iter().map(|p| Ty::Param(p.clone())).collect())) }
        let args: Vec<Ty> = sch.params.iter().map(|_| self.var()).collect();
        let s = |me: &Self, t: &Ty| me.subst(&me.zonk(t), &sch.params, &args);
        let t = fn_ty(p.iter().map(|t| s(self, t)).collect(), s(self, &r));
        for c in &sch.cons { let c = map_cons(c, &mut |t| s(self, t)); self.ck.pending.push(c) }
        Ok((t, args))
    }
    /// Works out the type of a function if that has not happened yet.
    pub fn ensure(&mut self, f: FnId) -> R<()> {
        if self.ck.funcs[f].stage != Stage::Todo { return Ok(()) }
        self.ck.funcs[f].stage = Stage::Doing;
        if self.ck.funcs[f].external.is_some() || self.ck.funcs[f].is_abstract { self.ck.funcs[f].stage = Stage::Done; return Ok(()) }
        let node = self.ck.funcs[f].node.clone();
        // functions are checked on their own, away from the place that asked for them
        let scopes = std::mem::replace(&mut self.ck.scopes, vec![vec![]]);
        let frames = std::mem::replace(&mut self.ck.frames, vec![Frame::top()]);
        let params = std::mem::take(&mut self.ck.params);
        let module = std::mem::replace(&mut self.ck.module, self.ck.funcs[f].module);
        let me = self.ck.self_ty.take();
        self.ck.level += 1;
        // the open types of the parameters belong to this function alone, so it can become generic
        let mut own = vec![];
        for t in self.ck.funcs[f].ptys.clone().iter().chain([&self.ck.funcs[f].ret.clone()]) { self.zonk(t).any(&mut |x| { if let Ty::Var(i) = x { own.push(*i) } false }); }
        for i in own { self.ck.tv[i as usize].1 = self.ck.level }
        let from = self.ck.pending.len();
        let r = self.function_body(f, &node).and_then(|_| self.guess(from));
        self.ck.level -= 1;
        if r.is_ok() { self.generalize(f, from) } else { self.ck.pending.truncate(from) }
        self.ck.funcs[f].stage = Stage::Done;
        (self.ck.scopes, self.ck.frames, self.ck.params, self.ck.module, self.ck.self_ty) = (scopes, frames, params, module, me);
        if let Err(Stop::Fail(d)) = r {
            self.report(*d);
            self.ck.funcs[f].body.get_or_insert(te(K::Error, Ty::Error, node.span));
            let open: Vec<Ty> = self.ck.funcs[f].ptys.iter().chain([&self.ck.funcs[f].ret]).cloned().collect();
            for t in open { if matches!(self.shallow(&t), Ty::Var(_)) { self.unify(&t, &Ty::Error); } }
        }
        Ok(())
    }
    fn function_body(&mut self, f: FnId, n: &N) -> R<()> {
        self.ck.frame_count += 1;
        let id = self.ck.frame_count;
        let i = self.ck.funcs[f].clone();
        for p in &i.scheme.params { self.ck.params.push((p.split('#').next().unwrap().into(), Ty::Param(p.clone()))) }
        let this = i.params.first().copied().filter(|v| &*self.ck.vars[*v].name == "self" && self.ck.vars[*v].span == n.span);
        self.ck.self_ty = this.map(|v| self.ck.vars[v].ty.clone());
        let declared = !n.get("result").is_none() || &*n.kind == "Constructor" || self.lang.conf.mode != Mode::Inferred;
        self.ck.frames.push(Frame { ret: i.ret.clone(), id, this, node: Some(n.clone()), ret_declared: declared, ..Frame::top() });
        self.push_scope();
        let ps = n.get("params").items().to_vec();
        // the parameters could not be read, which has been reported
        let Some(off) = i.params.len().checked_sub(ps.len()) else { self.ck.frames.pop(); self.pop_scope(); self.ck.funcs[f].body = Some(te(K::Error, Ty::Error, n.span)); return Ok(()) };
        for (k, v) in i.params.iter().enumerate() {
            self.ck.vars[*v].owner = id;
            self.ck.vars[*v].global = false;
            if k >= off {
                let p = self.meaning(ps[k - off].node().unwrap())?;
                let pn = self.name_part(&p, "name")?;
                self.ck.declared.insert(pn.id, *v);
                self.bind(&pn, Bind::Var(*v))
            }
        }
        let r = match n.get("body").node() {
            Some(b) => self.body(b, i.ret.clone(), declared),
            None => Ok(te(K::Unit, Ty::Unit, n.span)),
        };
        self.pop_scope();
        self.ck.frames.pop();
        self.ck.funcs[f].body = Some(r?);
        Ok(())
    }
    /// Turns what is still open into type parameters, so that a function works for many types.
    fn generalize(&mut self, f: FnId, from: usize) {
        let level = self.ck.level;
        let mut found: Vec<u32> = vec![];
        let open = |s: &Self, t: &Ty, found: &mut Vec<u32>| { s.zonk(t).any(&mut |x| { if let Ty::Var(i) = x && s.ck.tv[*i as usize].1 > level && !found.contains(i) { found.push(*i) } false }); };
        for t in self.ck.funcs[f].ptys.clone().iter().chain([&self.ck.funcs[f].ret.clone()]) { open(self, t, &mut found) }
        let mut mine = vec![];
        for c in self.ck.pending.split_off(from) {
            let mut ts = vec![];
            map_cons(&c, &mut |t| { ts.push(t.clone()); t.clone() });
            let own = ts.iter().any(|t| self.zonk(t).any(&mut |x| matches!(x, Ty::Param(_)) || matches!(x, Ty::Var(i) if self.ck.tv[*i as usize].1 > level)));
            if own { for t in &ts { open(self, t, &mut found) } mine.push(c) } else { self.ck.pending.push(c) }
        }
        for (k, i) in found.into_iter().enumerate() {
            let p: S = format!("{}#{f}g", if k < 26 { ((b'a' + k as u8) as char).to_string() } else { format!("t{k}") }).as_str().into();
            self.ck.tv[i as usize].0 = Some(Ty::Param(p.clone()));
            self.ck.funcs[f].scheme.params.push(p);
        }
        self.ck.funcs[f].scheme.cons = mine;
    }

    // ----- making expressions fit -----

    /// Changes an expression so that it has the wanted type, if that is allowed.
    pub fn coerce(&mut self, t: Te, to: &Ty, node: Option<&N>) -> R<Te> {
        let (a, b) = (self.shallow(&t.ty), self.shallow(to));
        let span = t.span;
        if a == b || matches!(a, Ty::Never | Ty::Error) || b == Ty::Error { return Ok(t) }
        let conv = |t: Te, b: &Ty| Ok(te(K::Conv(bx(t)), b.clone(), span));
        match (&a, &b) {
            (_, Ty::Any) => return if a == Ty::Unit && !self.dynamic() { Err(self.mismatch(&a, &b, span)) } else { conv(t, &b) },
            (Ty::Var(_), _) | (_, Ty::Var(_)) => return if self.unify(&a, &b) { Ok(t) } else { fail("this type would contain itself", span) },
            (Ty::Any, _) => return if self.lang.conf.mode == Mode::Inferred { Err(self.mismatch(&a, &b, span)) } else { conv(t, &b) },
            (Ty::Opt(x), Ty::Opt(y)) => if self.try_unify(x, y) { return Ok(t) },
            (_, Ty::Opt(x)) if a != Ty::Unit => { let t = self.coerce(t, x, node)?; return Ok(te(K::Some(bx(t)), b.clone(), span)) }
            (Ty::Text, Ty::CStr) | (Ty::CStr, Ty::Text) => return conv(t, &b),
            (_, Ty::Adt(..)) => { 
                if self.try_unify(&a, &b) { return Ok(t) }
                if self.is_subtype(&a, &b) { return conv(t, &b) }
            }
            _ => {}
        }
        if let K::Int(n) = t.k && b.is_num() && matches!(node.map(|n| &*n.kind), Some("IntLit" | "Neg")) { return Ok(te(if b.is_float() { K::Float(n as f64) } else { K::Int(n) }, b, span)) }
        match self.conversion(&a, &b) {
            Some(Conversion::Implicit) => return conv(t, &b),
            Some(Conversion::Code(e)) if node.is_some() => {
                let n = node.unwrap();
                let f = self.eval(&e, &env(None))?;
                let r = self.call(&f, vec![Val::Node(n.clone())], span)?;
                let r = self.node_of(r, span)?;
                self.ck.cache.insert(n.id, t);
                return self.infer_as(&r, Some(to));
            }
            _ => {}
        }
        if self.try_unify(&a, &b) { return Ok(t) }
        Err(self.mismatch(&a, &b, span))
    }
    pub fn is_subtype(&mut self, a: &Ty, b: &Ty) -> bool {
        let (a, b) = (self.shallow(a), self.shallow(b));
        if a == b { return true }
        let Ty::Adt(j, ..) = &b else { return false };
        if self.ck.implemented.contains(&(head(&a), *j)) { return true }
        let Ty::Adt(i, _, args) = &a else { return false };
        let x = self.ck.adts[*i as usize].clone();
        for p in x.parent.iter().chain(&x.interfaces) {
            let p = self.subst(p, &x.params, args);
            if matches!(&p, Ty::Adt(k, ..) if k == j) { return self.unify(&p, &b) }
            if self.is_subtype(&p, &b) { return true }
        }
        false
    }
    pub fn literal(&mut self, which: &str) -> Ty {
        let lang = self.lang;
        match lang.def.literals.iter().find(|l| &*l.0 == which) {
            Some(l) => self.ty_ex(&l.1, &[]).unwrap_or(Ty::Error),
            None if which == "integer" => self.user_type("Int").unwrap_or(I64),
            None => self.user_type("Float").unwrap_or(Ty::Float(64)),
        }
    }
    pub fn name_part(&mut self, n: &N, p: &str) -> R<Name> {
        match n.get(p) {
            Val::Name(x) => Ok(x.clone()),
            Val::Text(t) => Ok(Name::new(t, n.span)),
            Val::Node(x) if &*x.kind == "Var" => { let x = x.clone(); self.name_part(&x, "name") }
            o => fail(format!("`{}` needs a name for `{p}`, but this is {}", n.kind, o.describe()), n.span),
        }
    }
    pub fn unknown_name(&mut self, n: &Name) -> Stop {
        if let Some(v) = self.ck.globals_later.get(&n.text) { let s = self.ck.vars[*v].span; return stop(Diag::error(format!("`{}` is used before it is declared", n.text), n.span).note("it is declared here", s)) }
        let all = self.visible();
        let mut d = Diag::error(format!("there is no `{}` here", n.text), n.span).label("not declared");
        if let Some(s) = similar(&n.text, all.iter().map(|s| &**s)).first() { d = d.help(format!("did you mean `{s}`?")) }
        stop(d)
    }
    /// Whether an operator can be used on values of this type at all.
    pub fn is_binary(k: &str) -> bool { core::BINARY.contains(&k) }
}

/// Applies a function to all types in a question.
pub fn map_cons(c: &Cons, s: &mut dyn FnMut(&Ty) -> Ty) -> Cons {
    match c {
        Cons::Bin { op, l, r, res, spans, span } => Cons::Bin { op: op.clone(), l: s(l), r: s(r), res: s(res), spans: *spans, span: *span },
        Cons::Un { op, v, res, span } => Cons::Un { op: op.clone(), v: s(v), res: s(res), span: *span },
        Cons::Member { obj, name, args, res, span } => Cons::Member { obj: s(obj), name: name.clone(), args: args.as_ref().map(|a| a.iter().map(&mut *s).collect()), res: s(res), span: *span },
        Cons::Index { obj, index, res, span } => Cons::Index { obj: s(obj), index: s(index), res: s(res), span: *span },
        Cons::Iter { src, item, span } => Cons::Iter { src: s(src), item: s(item), span: *span },
        Cons::Call { f, args, res, span } => Cons::Call { f: s(f), args: args.iter().map(&mut *s).collect(), res: s(res), span: *span },
    }
}
