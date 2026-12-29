//! Turns a checked program into LLVM IR.
//!
//! The IR is written as text and then read by LLVM. Generic functions are compiled once for each
//! set of types they are used with. Every value is an LLVM value: numbers and truth values as
//! they are, structs and options inline, everything else as a pointer to memory that the
//! collector in `runtime.c` looks after.
use crate::typing::check::*;
use crate::diag::*;
use crate::meaning::interp::Cx;
use crate::typing::typed::*;
use crate::typing::types::{I64, Ty};
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use std::rc::Rc;

type V = String;

enum Cleanup { Run(Te) }
struct LoopG { label: Option<S>, brk: String, cont: String, slot: Option<(String, Ty)>, cleanups: usize, is_switch: bool }
#[derive(Clone)]
struct Handler { label: String, cleanups: usize }

/// The function that is being written.
struct Fg { allocas: String, body: String, vars: HashMap<VarId, String>, loops: Vec<LoopG>, cleanups: Vec<Cleanup>, handlers: Vec<Handler>, ret: Ty, sub: Rc<Vec<(S, Ty)>>, closed: bool, direct: bool, main: bool }

pub struct Gen<'c, 'l> {
    cx: &'c mut Cx<'l>,
    globals: String,
    funcs: String,
    decls: BTreeSet<String>,
    strings: HashMap<String, String>,
    texts: HashMap<S, String>,
    helpers: HashMap<String, String>,
    insts: HashMap<String, String>,
    queue: Vec<(FnId, Vec<Ty>, String)>,
    n: usize,
    f: Fg,
    pub libs: Vec<S>,
    roots: Vec<(String, Ty)>,
    seen_globals: BTreeSet<VarId>,
    exceptions: bool,
}

fn escape(b: &[u8]) -> String { let mut s = String::new(); for c in b { if (32..127).contains(c) && *c != b'"' && *c != b'\\' { s.push(*c as char) } else { let _ = write!(s, "\\{c:02X}"); } } s }
fn fg(ret: Ty, sub: Rc<Vec<(S, Ty)>>) -> Fg { Fg { allocas: String::new(), body: String::new(), vars: HashMap::new(), loops: vec![], cleanups: vec![], handlers: vec![], ret, sub, closed: false, direct: false, main: false } }

pub struct Output { pub ir: String, pub libs: Vec<S> }

/// Writes the IR of a whole program. The program starts in `@ling_main`.
pub fn generate(cx: &mut Cx, p: &Program) -> Result<Output, Vec<Diag>> {
    let exceptions = cx.lang.conf.errors == Errors::Exceptions;
    let mut g = Gen { cx, globals: String::new(), funcs: String::new(), decls: BTreeSet::new(), strings: HashMap::new(), texts: HashMap::new(), helpers: HashMap::new(), insts: HashMap::new(), queue: vec![], n: 0, f: fg(Ty::Unit, Rc::new(vec![])), libs: vec![], roots: vec![], seen_globals: BTreeSet::new(), exceptions };
    g.f.main = true;
    g.ex(&p.main);
    if let Some(e) = p.entry { let name = g.fn_name(e, vec![]); let r = g.lt(&g.cx.funcs(e).ret.clone()); let cc = g.cc(); g.line(&format!("call {cc}{r} {name}()")); g.after_call(); }
    g.line("ret void");
    let body = std::mem::replace(&mut g.f, fg(Ty::Unit, Rc::new(vec![])));
    // functions that C code can call are compiled even if the program does not use them
    for f in 0..g.cx.ck.funcs.len() { if g.cx.ck.funcs[f].linkage_c && g.cx.ck.funcs[f].scheme.params.is_empty() { g.fn_name(f, vec![]); } }
    while let Some((f, targs, name)) = g.queue.pop() { g.function(f, targs, &name) }
    let mut init = String::new();
    for (r, t) in std::mem::take(&mut g.roots) { let l = g.lt(&t); g.n += 1; let _ = writeln!(init, "  %rs{0} = getelementptr {l}, ptr null, i64 1\n  %rn{0} = ptrtoint ptr %rs{0} to i64\n  call void @ling_root(ptr {r}, i64 %rn{0})", g.n); g.decls.insert("declare void @ling_root(ptr, i64)".into()); }
    let mut out = String::from("%any = type { i64, i64 }\n");
    out += &g.globals;
    out += &g.funcs;
    let _ = write!(out, "define void @ling_main() {{\nentry:\n{}{init}{}}}\n", body.allocas, body.body);
    for d in &g.decls { out += d; out.push('\n') }
    if g.exceptions { out += "@ling_exc_flag = external global i64\n@ling_exc_value = external global %any\n" }
    let libs = g.libs.clone();
    if g.cx.diags.iter().any(|d| d.level == Level::Error) { return Err(std::mem::take(&mut g.cx.diags)) }
    Ok(Output { ir: out, libs })
}

impl<'l> Cx<'l> { fn funcs(&self, f: FnId) -> &FnInfo { &self.ck.funcs[f] } }

impl Gen<'_, '_> {
    // ----- writing -----

    fn id(&mut self, p: &str) -> String { self.n += 1; format!("{p}{}", self.n) }
    fn line(&mut self, s: &str) {
        if self.f.closed { let l = self.id("dead"); let _ = writeln!(self.f.body, "{l}:"); self.f.closed = false }
        let _ = writeln!(self.f.body, "  {s}");
        if s.starts_with("ret ") || s.starts_with("br ") || s.starts_with("unreachable") || s.starts_with("switch ") { self.f.closed = true }
    }
    fn set(&mut self, s: &str) -> V { let r = self.id("%v"); self.line(&format!("{r} = {s}")); r }
    fn label(&mut self, l: &str) { if !self.f.closed { let _ = writeln!(self.f.body, "  br label %{l}"); } let _ = writeln!(self.f.body, "{l}:"); self.f.closed = false }
    fn jump(&mut self, l: &str) { if !self.f.closed { self.line(&format!("br label %{l}")) } }
    fn branch(&mut self, c: &str, a: &str, b: &str) { self.line(&format!("br i1 {c}, label %{a}, label %{b}")) }
    fn alloca(&mut self, t: &str) -> V { let r = self.id("%s"); let _ = writeln!(self.f.allocas, "  {r} = alloca {t}\n  store {t} zeroinitializer, ptr {r}"); r }
    fn store(&mut self, t: &str, v: &str, p: &str) { self.line(&format!("store {t} {v}, ptr {p}")) }
    fn load(&mut self, t: &str, p: &str) -> V { self.set(&format!("load {t}, ptr {p}")) }
    fn spill(&mut self, t: &str, v: &str) -> V { let s = self.alloca(t); self.store(t, v, &s); s }
    /// Calls a runtime function. `args` are pairs of type and value.
    fn rt(&mut self, ret: &str, name: &str, args: &[(&str, &str)]) -> V {
        let extra = if name.starts_with("trap") { " noreturn" } else { "" };
        self.decls.insert(format!("declare {ret} @ling_{name}({}){extra}", args.iter().map(|a| a.0).collect::<Vec<_>>().join(", ")));
        let c = format!("call {ret} @ling_{name}({})", args.iter().map(|a| format!("{} {}", a.0, a.1)).collect::<Vec<_>>().join(", "));
        if ret == "void" { self.line(&c); "0".into() } else { self.set(&c) }
    }
    fn cstr(&mut self, s: &str) -> V {
        if let Some(x) = self.strings.get(s) { return x.clone() }
        let n = self.id("@c");
        let _ = writeln!(self.globals, "{n} = private unnamed_addr constant [{} x i8] c\"{}\\00\"", s.len() + 1, escape(s.as_bytes()));
        self.strings.insert(s.into(), n.clone());
        n
    }
    fn text(&mut self, s: &S) -> V {
        if let Some(x) = self.texts.get(s) { return x.clone() }
        let n = self.id("@t");
        let _ = writeln!(self.globals, "{n} = private unnamed_addr constant {{ i64, [{} x i8] }} {{ i64 {}, [{} x i8] c\"{}\\00\" }}", s.len() + 1, s.len(), s.len() + 1, escape(s.as_bytes()));
        self.texts.insert(s.clone(), n.clone());
        n
    }
    fn at(&mut self, s: Span) -> V { if s.file == 0 { return self.cstr("") } let (l, c) = line_col(s); let t = format!("{}:{l}:{c}", file(s.file).name); self.cstr(&t) }
    fn trap(&mut self, msg: &str, s: Span) { let (m, a) = (self.cstr(msg), self.at(s)); self.rt("void", "trap", &[("ptr", &m), ("ptr", &a)]); self.line("unreachable") }
    fn trap_if(&mut self, c: &str, msg: &str, s: Span) { let (bad, ok) = (self.id("trap"), self.id("ok")); self.branch(c, &bad, &ok); self.label(&bad); self.trap(msg, s); self.label(&ok) }
    fn problem(&mut self, m: impl Into<String>, s: Span) { self.cx.report(Diag::error(m, s)) }
    fn size(&mut self, t: &Ty) -> V { let l = self.lt(t); let p = self.set(&format!("getelementptr {l}, ptr null, i64 1")); self.set(&format!("ptrtoint ptr {p} to i64")) }
    fn field(&mut self, t: &str, p: &str, i: usize) -> V { self.set(&format!("getelementptr {t}, ptr {p}, i32 0, i32 {i}")) }
    fn part(&mut self, t: &str, v: &str, i: usize) -> V { self.set(&format!("extractvalue {t} {v}, {i}")) }
    fn with(&mut self, t: &str, v: &str, et: &str, e: &str, i: usize) -> V { self.set(&format!("insertvalue {t} {v}, {et} {e}, {i}")) }
    fn build(&mut self, t: &str, parts: &[(String, String)]) -> V { let mut v = "undef".to_string(); for (i, (pt, p)) in parts.iter().enumerate() { v = self.with(t, &v, pt, p, i) } v }

    // ----- types -----

    /// The type in this copy of the function, without type parameters.
    fn ct(&self, t: &Ty) -> Ty {
        let t = self.cx.zonk(t);
        t.map(&mut |x| match x { Ty::Param(p) => Some(self.f.sub.iter().rev().find(|s| s.0 == *p).map_or(Ty::Unit, |s| s.1.clone())), Ty::Var(_) | Ty::Never | Ty::Error => Some(Ty::Unit), _ => None })
    }
    fn kind(&self, t: &Ty) -> Option<AdtKind> { if let Ty::Adt(i, ..) = t { Some(self.cx.ck.adts[*i as usize].kind) } else { None } }
    fn lt(&mut self, t: &Ty) -> String { let t = self.ct(t); self.lt_in(&t, 0) }
    fn lt_in(&mut self, t: &Ty, depth: usize) -> String {
        let mut r = |t: &Ty| self.lt_in(t, depth + 1);
        match t {
            Ty::Int(b, _) => format!("i{b}"),
            Ty::Float(16) => "half".into(), Ty::Float(32) => "float".into(), Ty::Float(_) => "double".into(),
            Ty::Bool => "i1".into(), Ty::Char => "i32".into(), Ty::Any => "%any".into(),
            Ty::Text | Ty::CStr | Ty::List(_) | Ty::Map(..) | Ty::Ptr(_) | Ty::Fn(..) => "ptr".into(),
            Ty::Opt(t) => format!("{{ i1, {} }}", r(t)),
            Ty::Res(a, b) => { let a = r(a); format!("{{ i1, {a}, {} }}", r(b)) }
            Ty::Range(t) => { let t = r(t); format!("{{ {t}, {t}, {t}, i1 }}") }
            Ty::Tuple(v) => format!("{{ {} }}", v.iter().map(r).collect::<Vec<_>>().join(", ")),
            Ty::Adt(i, name, _) if self.cx.ck.adts[*i as usize].kind == AdtKind::Struct => {
                if depth > 40 { let s = self.cx.ck.adts[*i as usize].span; self.problem(format!("the struct `{name}` contains itself, so it would never end; use a list, an enum or a class in between"), s); return "ptr".into() }
                let f = self.cx.all_fields(t);
                format!("{{ {} }}", f.iter().map(|f| { let t = self.ct(&f.1); self.lt_in(&t, depth + 1) }).collect::<Vec<_>>().join(", "))
            }
            Ty::Adt(..) => "ptr".into(),
            _ => "i8".into(),
        }
    }
    fn signed(&self, t: &Ty) -> bool { matches!(self.ct(t), Ty::Int(_, true)) }
    /// How a map tells keys apart, and how lists are sorted.
    fn key_kind(&mut self, t: &Ty, s: Span) -> i64 {
        match self.ct(t) { Ty::Int(_, false) => 4, Ty::Int(..) | Ty::Bool | Ty::Char => 0, Ty::Text => 1, Ty::Any => 2, Ty::Float(64) => 3, Ty::Unit => 0, t => { self.problem(format!("not implemented yet: {t} as the key of a map, or as something to sort"), s); 0 } }
    }

    // ----- functions -----

    fn cc(&self) -> &'static str { if self.cx.lang.conf.tail_calls { "tailcc " } else { "" } }
    fn fn_name(&mut self, f: FnId, targs: Vec<Ty>) -> V {
        let i = &self.cx.ck.funcs[f];
        if let Some((sym, lib, variadic)) = i.external.clone() {
            let (ptys, ret, span) = (i.ptys.clone(), i.ret.clone(), i.node.span);
            if let Some(l) = lib && !self.libs.contains(&l) { self.libs.push(l) }
            let mut ps: Vec<String> = ptys.iter().map(|t| { let c = self.ct(t); self.c_type(&c, span) }).collect();
            if variadic { ps.push("...".into()) }
            let r = self.ct(&ret);
            let r = if r == Ty::Unit { "void".into() } else { self.c_type(&r, span) };
            self.decls.insert(format!("declare {r} @\"{sym}\"({})", ps.join(", ")));
            return format!("@\"{sym}\"");
        }
        let key = format!("{f} {targs:?}");
        if let Some(n) = self.insts.get(&key) { return n.clone() }
        let clean: String = i.name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '.' }).collect();
        let name = if i.linkage_c { format!("@\"{}\"", i.name) } else { format!("@f{}.{clean}", self.insts.len()) };
        self.insts.insert(key, name.clone());
        if self.insts.len() > 20_000 { self.problem("this function would need an endless number of copies for different types", self.cx.ck.funcs[f].node.span); return name }
        self.queue.push((f, targs, name.clone()));
        name
    }
    fn c_type(&mut self, t: &Ty, s: Span) -> String {
        if !matches!(t, Ty::Int(..) | Ty::Float(32 | 64) | Ty::Bool | Ty::Char | Ty::CStr | Ty::Ptr(_) | Ty::Text) { self.problem(format!("{t} cannot be passed to or from a C function"), s) }
        self.lt(t)
    }
    fn function(&mut self, f: FnId, targs: Vec<Ty>, name: &str) {
        let i = self.cx.ck.funcs[f].clone();
        let Some(body) = i.body else { return };
        let sub: Vec<(S, Ty)> = i.scheme.params.iter().cloned().zip(targs).collect();
        self.f = fg(i.ret.clone(), Rc::new(sub));
        self.f.direct = true;
        let mut ps = vec![];
        for (k, v) in i.params.iter().enumerate() { let t = self.lt(&i.ptys[k]); ps.push(format!("{t} %a{k}")); self.bind(*v, &format!("%a{k}")) }
        self.finish(name, &ps, &body, !i.linkage_c)
    }
    /// Writes the body of a function and puts the function into the module.
    fn finish(&mut self, name: &str, ps: &[String], body: &Te, own: bool) {
        if self.cx.lang.conf.tail_calls { self.tail(body) } else { let r = self.ex(body); if !self.f.closed { let t = self.lt(&self.f.ret.clone()); let v = if matches!(self.cx.zonk(&body.ty), Ty::Never) { "undef".into() } else { r }; self.line(&format!("ret {t} {v}")) } }
        let ret = self.lt(&self.f.ret.clone());
        let f = std::mem::replace(&mut self.f, fg(Ty::Unit, Rc::new(vec![])));
        let end = if f.closed { "" } else { "  unreachable\n" };
        let (link, cc) = if own { ("internal ", if f.direct { self.cc() } else { "" }) } else { ("", "") };
        let _ = write!(self.funcs, "define {link}{cc}{ret} {name}({}) {{\nentry:\n{}{}{end}}}\n", ps.join(", "), f.allocas, f.body);
    }
    /// The last thing a function does. A call in this place takes over the stack of the function.
    fn tail(&mut self, t: &Te) {
        let plain = self.f.cleanups.is_empty() && self.f.handlers.is_empty() && !self.exceptions && self.f.direct;
        let ret = self.ct(&self.f.ret.clone());
        match &t.k {
            K::Block(v) if !v.is_empty() && !v.iter().any(|x| matches!(x.k, K::Defer(_))) => { for x in &v[..v.len() - 1] { self.ex(x); } self.tail(&v[v.len() - 1]) }
            K::If(c, a, Some(b)) => { let c = self.ex(c); let (x, y) = (self.id("then"), self.id("else")); self.branch(&c, &x, &y); self.label(&x); self.tail(a); self.label(&y); self.tail(b) }
            K::Return(Some(v)) => self.tail(v),
            K::Match(v, arms) => { let vt = v.ty.clone(); let x = self.ex(v); for a in arms { let next = self.id("arm"); self.pattern(&a.pat, &x, &vt, &next); if let Some(g) = &a.guard { let g = self.ex(g); let ok = self.id("ok"); self.branch(&g, &ok, &next); self.label(&ok) } self.tail(&a.body); self.label(&next) } self.line("unreachable") }
            K::Call(f, args) if plain && matches!(&f.k, K::Fn(i, _) if self.cx.ck.funcs[*i].external.is_none()) && self.ct(&t.ty) == ret => {
                let K::Fn(i, targs) = &f.k else { unreachable!() };
                let targs = targs.iter().map(|t| self.ct(t)).collect();
                let name = self.fn_name(*i, targs);
                let a = self.args(args);
                let r = self.lt(&ret);
                let v = self.set(&format!("musttail call tailcc {r} {name}({a})"));
                self.line(&format!("ret {r} {v}"))
            }
            _ => { let v = self.ex(t); if !self.f.closed { self.unwind_to(0); let r = self.lt(&ret); let v = if self.cx.zonk(&t.ty) == Ty::Never { "undef".into() } else { v }; self.line(&format!("ret {r} {v}")) } }
        }
    }
    fn args(&mut self, args: &[Te]) -> String { args.iter().map(|a| { let v = self.ex(a); format!("{} {v}", self.lt(&a.ty)) }).collect::<Vec<_>>().join(", ") }

    // ----- variables -----

    fn boxed(&self, v: VarId) -> bool { let x = &self.cx.ck.vars[v]; x.captured && x.assigned && !x.global }
    /// Makes a variable and stores its first value.
    fn bind(&mut self, v: VarId, val: &str) {
        let ty = self.cx.ck.vars[v].ty.clone();
        let t = self.lt(&ty);
        if self.cx.ck.vars[v].global { let p = self.place_of(v); self.store(&t, val, &p); return }
        if self.boxed(v) {
            let n = self.size(&ty);
            let b = self.rt("ptr", "alloc", &[("i64", &n)]);
            self.store(&t, val, &b);
            let s = match self.f.vars.get(&v) { Some(s) => s.clone(), None => self.alloca("ptr") };
            self.store("ptr", &b, &s);
            self.f.vars.insert(v, s);
        } else {
            let s = match self.f.vars.get(&v) { Some(s) => s.clone(), None => self.alloca(&t) };
            self.store(&t, val, &s);
            self.f.vars.insert(v, s);
        }
    }
    /// The address of a variable.
    fn place_of(&mut self, v: VarId) -> V {
        if self.cx.ck.vars[v].global {
            let n = format!("@g{v}");
            if self.seen_globals.insert(v) { let ty = self.cx.ck.vars[v].ty.clone(); let t = self.lt(&ty); let _ = writeln!(self.globals, "{n} = internal global {t} zeroinitializer"); let ty = self.ct(&ty); self.roots.push((n.clone(), ty)) }
            return n;
        }
        let s = match self.f.vars.get(&v) {
            Some(s) => s.clone(),
            // declared in a part of the program that was left out, or not yet reached
            None => { let ty = self.cx.ck.vars[v].ty.clone(); let t = self.lt(&ty); if self.boxed(v) { self.bind(v, "zeroinitializer") } else { let s = self.alloca(&t); self.f.vars.insert(v, s); } self.f.vars[&v].clone() }
        };
        if self.boxed(v) { self.load("ptr", &s) } else { s }
    }

    // ----- leaving early -----

    fn cleanup(&mut self, i: usize) { let Cleanup::Run(t) = &self.f.cleanups[i]; let t = t.clone(); let rest = self.f.cleanups.split_off(i); self.ex(&t); self.f.cleanups.truncate(i); self.f.cleanups.extend(rest) }
    fn unwind_to(&mut self, n: usize) { for i in (n..self.f.cleanups.len()).rev() { self.cleanup(i) } }
    /// After a call that may have thrown: go to the handler if it did.
    fn after_call(&mut self) {
        if !self.exceptions { return }
        let c = self.load("i64", "@ling_exc_flag");
        let c = self.set(&format!("icmp ne i64 {c}, 0"));
        let (bad, ok) = (self.id("thrown"), self.id("ok"));
        self.line(&format!("br i1 {c}, label %{bad}, label %{ok}, !prof !{{!\"branch_weights\", i32 1, i32 10000}}"));
        self.label(&bad);
        self.throw_on();
        self.label(&ok)
    }
    /// Hands the current exception to the next handler, or to the caller.
    fn throw_on(&mut self) {
        let h = self.f.handlers.last().cloned();
        let to = h.as_ref().map_or(0, |h| h.cleanups);
        if self.f.cleanups.len() > to {
            // clean-up code runs as if nothing had been thrown
            let old = self.load("%any", "@ling_exc_value");
            let s = self.spill("%any", &old);
            self.store("i64", "0", "@ling_exc_flag");
            let hs = std::mem::take(&mut self.f.handlers);
            self.unwind_to(to);
            self.f.handlers = hs;
            let old = self.load("%any", &s);
            self.store("%any", &old, "@ling_exc_value");
            self.store("i64", "1", "@ling_exc_flag");
        }
        match h { Some(h) => self.jump(&h.label), None => { let t = self.lt(&self.f.ret.clone()); if self.f.main { self.line("ret void") } else { self.line(&format!("ret {t} undef")) } } }
    }

    // ----- expressions -----

    fn block(&mut self, v: &[Te]) -> V {
        let n = self.f.cleanups.len();
        let mut r = "0".to_string();
        for (i, x) in v.iter().enumerate() {
            if let K::Defer(b) = &x.k { self.f.cleanups.push(Cleanup::Run((**b).clone())); continue }
            r = self.ex(x);
            if i + 1 < v.len() { r = "0".into() }
        }
        if self.f.cleanups.len() > n { if !self.f.closed { self.unwind_to(n) } self.f.cleanups.truncate(n) }
        r
    }
    /// A value that depends on the path taken: both branches store it, then it is read.
    fn slot(&mut self, t: &Ty) -> (V, String) { let l = self.lt(t); let s = self.alloca(&l); (s, l) }
    fn into(&mut self, t: &Te, slot: &str, l: &str) { let v = self.ex(t); if !self.f.closed && self.cx.zonk(&t.ty) != Ty::Never { self.store(l, &v, slot) } }

    pub fn ex(&mut self, t: &Te) -> V {
        let s = t.span;
        match &t.k {
            K::Error => "undef".into(),
            K::Unit => "0".into(),
            K::Nil => "zeroinitializer".into(),
            K::Int(n) => match self.ct(&t.ty) { Ty::Float(_) => self.float(*n as f64, &t.ty), _ => n.to_string() },
            K::Float(f) => self.float(*f, &t.ty),
            K::Bool(b) => (if *b { "true" } else { "false" }).into(),
            K::Char(c) => (*c as u32).to_string(),
            K::Text(x) => self.text(x),
            K::Var(v) => { let p = self.place_of(*v); let l = self.lt(&t.ty); self.load(&l, &p) }
            K::Fn(f, targs) => self.fn_value(*f, targs, &t.ty),
            K::Let(v, x) => {
                let l = self.lt(&self.cx.ck.vars[*v].ty.clone());
                // a function can use itself, so its variable exists first
                if self.boxed(*v) && matches!(&x, Some(x) if has_lambda(x)) { self.bind(*v, "zeroinitializer"); let x = self.ex(x.as_ref().unwrap()); let p = self.place_of(*v); self.store(&l, &x, &p); return "0".into() }
                let x = match x { Some(x) => self.ex(x), None => self.zero(&self.cx.ck.vars[*v].ty.clone()) };
                if !self.f.closed { self.bind(*v, &x) }
                "0".into()
            }
            K::LetPat(p, x) => {
                let v = self.ex(x);
                let (bad, ok) = (self.id("nomatch"), self.id("ok"));
                self.pattern(p, &v, &x.ty, &bad);
                self.jump(&ok);
                self.label(&bad);
                self.trap("the value does not have the expected form", s);
                self.label(&ok);
                "0".into()
            }
            K::Assign(p, x) => { let v = self.ex(x); let l = self.lt(&p.ty); let p = self.place(p, true); self.store(&l, &v, &p); "0".into() }
            K::Update { target, op, value, old } => {
                let p = self.place(target, false);
                let l = self.lt(&target.ty);
                let a = self.load(&l, &p);
                let b = self.ex(value);
                let (r, rt) = self.bin(op, &a, &target.ty, &b, &value.ty, s);
                let r = self.conv(&r, &rt, &target.ty, s);
                self.store(&l, &r, &p);
                if *old { a } else { r }
            }
            K::Block(v) => self.block(v),
            K::Defer(b) => { self.ex(b); "0".into() }
            K::If(c, a, b) => {
                let c = self.ex(c);
                let (x, y, z) = (self.id("then"), self.id("else"), self.id("end"));
                let (slot, l) = self.slot(&t.ty);
                self.branch(&c, &x, if b.is_some() { &y } else { &z });
                self.label(&x);
                self.into(a, &slot, &l);
                self.jump(&z);
                if let Some(b) = b { self.label(&y); self.into(b, &slot, &l); self.jump(&z) }
                self.label(&z);
                self.load(&l, &slot)
            }
            K::And(a, b) | K::Or(a, b) => {
                let and = matches!(t.k, K::And(..));
                let slot = self.alloca("i1");
                let a = self.ex(a);
                self.store("i1", &a, &slot);
                let (m, z) = (self.id("rhs"), self.id("end"));
                if and { self.branch(&a, &m, &z) } else { self.branch(&a, &z, &m) }
                self.label(&m);
                let b = self.ex(b);
                if !self.f.closed { self.store("i1", &b, &slot) }
                self.label(&z);
                self.load("i1", &slot)
            }
            K::Truthy(x) => { let v = self.ex(x); self.truthy(&v, &x.ty, s) }
            K::Loop { label, cond, body, step, otherwise, post } => {
                let (top, cont, end, done) = (self.id("loop"), self.id("next"), self.id("end"), self.id("done"));
                let slot = if matches!(self.ct(&t.ty), Ty::Unit) { None } else { Some((self.slot(&t.ty).0, t.ty.clone())) };
                self.label(&top);
                if let (Some(c), false) = (cond, post) { let c = self.ex(c); let b = self.id("body"); self.branch(&c, &b, &done); self.label(&b) }
                self.f.loops.push(LoopG { label: label.clone(), brk: end.clone(), cont: cont.clone(), slot: slot.clone(), cleanups: self.f.cleanups.len(), is_switch: false });
                self.ex(body);
                self.f.loops.pop();
                self.label(&cont);
                if let Some(x) = step { self.ex(x); }
                match (cond, post) { (Some(c), true) => { let c = self.ex(c); self.branch(&c, &top, &done) } _ => self.jump(&top) }
                self.label(&done);
                if let Some(o) = otherwise { self.ex(o); }
                self.label(&end);
                match slot { Some((p, ty)) => { let l = self.lt(&ty); self.load(&l, &p) } None => "0".into() }
            }
            K::ForEach { label, pat, source, body, otherwise } => { self.for_each(label, pat, source, body, otherwise); "0".into() }
            K::Break(l, v) => {
                let i = self.f.loops.iter().rposition(|x| l.is_none() || x.label == *l).unwrap();
                let (to, slot, n) = (self.f.loops[i].brk.clone(), self.f.loops[i].slot.clone(), self.f.loops[i].cleanups);
                if let Some(v) = v { let x = self.ex(v); if let Some((p, ty)) = slot { let l = self.lt(&ty); self.store(&l, &x, &p) } }
                self.unwind_to(n);
                self.jump(&to);
                "undef".into()
            }
            K::Continue(l) => { let i = self.f.loops.iter().rposition(|x| if l.is_none() { !x.is_switch } else { x.label == *l }).unwrap(); let (to, n) = (self.f.loops[i].cont.clone(), self.f.loops[i].cleanups); self.unwind_to(n); self.jump(&to); "undef".into() }
            K::Return(v) => {
                if self.cx.lang.conf.tail_calls && self.f.cleanups.is_empty() && self.f.handlers.is_empty() && let Some(v) = v { self.tail(v); return "undef".into() }
                let (r, l) = (match v { Some(v) => self.ex(v), None => "0".into() }, self.lt(&self.f.ret.clone()));
                self.unwind_to(0);
                self.line(&format!("ret {l} {r}"));
                "undef".into()
            }
            K::Bin(op, a, b) => { let x = self.ex(a); let y = self.ex(b); let (r, rt) = self.bin(op, &x, &a.ty, &y, &b.ty, s); self.conv(&r, &rt, &t.ty, s) }
            K::Un(op, a) => {
                let x = self.ex(a);
                let ty = self.ct(&a.ty);
                let l = self.lt(&ty);
                match (&**op, &ty) {
                    ("Not", _) => self.set(&format!("xor i1 {x}, true")),
                    ("BitNot", _) => self.set(&format!("xor {l} {x}, -1")),
                    (_, Ty::Float(_)) => self.set(&format!("fneg {l} {x}")),
                    (_, Ty::Any) => { let (p, o, a) = (self.spill("%any", &x), self.alloca("%any"), self.at(s)); self.rt("void", "any_neg", &[("ptr", &p), ("ptr", &o), ("ptr", &a)]); self.load("%any", &o) }
                    _ => self.arith("Sub", "0", &x, &ty, s),
                }
            }
            K::Call(f, args) => self.call(f, args, &t.ty, s),
            K::Method { obj, name, args, parent } => self.method(obj, name, args, *parent, &t.ty, s),
            K::Rt(n, a) => self.builtin(n, a, &t.ty, s),
            K::Intrinsic(n, a) => self.intrinsic(n, a, &t.ty, s),
            K::List(items) => {
                let Ty::List(it) = self.ct(&t.ty) else { return "undef".into() };
                let (n, l) = (self.size(&it), self.lt(&it));
                if items.iter().all(|i| !i.0) {
                    let r = self.rt("ptr", "list_new", &[("i64", &n), ("i64", &items.len().to_string())]);
                    for (i, (_, x)) in items.iter().enumerate() { let v = self.ex(x); let d = self.data(&r); let p = self.set(&format!("getelementptr {l}, ptr {d}, i64 {i}")); self.store(&l, &v, &p) }
                    return r;
                }
                let r = self.rt("ptr", "list_new", &[("i64", &n), ("i64", "0")]);
                for (spread, x) in items { let v = self.ex(x); if *spread { self.rt("void", "list_extend", &[("ptr", &r), ("ptr", &v), ("i64", &n)]); } else { let p = self.rt("ptr", "list_push", &[("ptr", &r), ("i64", &n)]); self.store(&l, &v, &p) } }
                r
            }
            K::Map(items) => {
                let Ty::Map(k, v) = self.ct(&t.ty) else { return "undef".into() };
                let (ks, vs, kind) = (self.size(&k), self.size(&v), self.key_kind(&k, s).to_string());
                let m = self.rt("ptr", "map_new", &[("i64", &ks), ("i64", &vs), ("i64", &kind)]);
                let (kl, vl) = (self.lt(&k), self.lt(&v));
                for (a, b) in items { let a = self.ex(a); let b = self.ex(b); let p = self.spill(&kl, &a); let p = self.rt("ptr", "map_set", &[("ptr", &m), ("ptr", &p)]); self.store(&vl, &b, &p) }
                m
            }
            K::Object(items) => {
                let m = self.rt("ptr", "map_new", &[("i64", "16"), ("i64", "16"), ("i64", "2")]);
                for (a, b) in items { let a = self.ex(a); let b = self.ex(b); let p = self.spill("%any", &a); let p = self.rt("ptr", "map_set", &[("ptr", &m), ("ptr", &p)]); self.store("%any", &b, &p) }
                self.any(6, &m)
            }
            K::Tuple(v) => { let l = self.lt(&t.ty); let p: Vec<_> = v.iter().map(|x| { let y = self.ex(x); (self.lt(&x.ty), y) }).collect(); self.build(&l, &p) }
            K::Range(a, b, inc, step) => { let l = self.lt(&t.ty); let e = self.lt(&a.ty); let (x, y) = (self.ex(a), self.ex(b)); let z = match step { Some(s) => self.ex(s), None => "1".into() }; self.build(&l, &[(e.clone(), x), (e.clone(), y), (e, z), ("i1".into(), inc.to_string())]) }
            K::Field(o, name) => {
                let ty = self.ct(&o.ty);
                if ty == Ty::Any { let v = self.ex(o); let (p, n, a) = (self.spill("%any", &v), self.text(name), self.at(s)); let p = self.rt("ptr", "any_field", &[("ptr", &p), ("ptr", &n), ("i64", "0"), ("ptr", &a)]); return self.load("%any", &p) }
                let v = self.ex(o);
                self.get_field(&v, &ty, name, s).0
            }
            K::Index(o, i) => self.index(o, i, &t.ty, s),
            K::Slice(o, a, b, _) => {
                let v = self.ex(o);
                let a = match a { Some(a) => self.ex(a), None => "0".into() };
                let b = match b { Some(b) => self.ex(b), None => i64::MAX.to_string() };
                match self.ct(&o.ty) {
                    Ty::List(t) => { let n = self.size(&t); self.rt("ptr", "list_slice", &[("ptr", &v), ("i64", &a), ("i64", &b), ("i64", &n)]) }
                    Ty::Text => self.rt("ptr", "text_slice", &[("ptr", &v), ("i64", &a), ("i64", &b)]),
                    _ => { let (p, r, at) = (self.spill("%any", &v), self.alloca("%any"), self.at(s)); self.rt("void", "any_slice", &[("ptr", &p), ("i64", &a), ("i64", &b), ("ptr", &r), ("ptr", &at)]); self.load("%any", &r) }
                }
            }
            K::Record(fields, base) => {
                let ty = self.ct(&t.ty);
                let all = self.cx.all_fields(&ty);
                let class = self.kind(&ty) == Some(AdtKind::Class);
                if class {
                    let l = self.object_type(&ty);
                    let o = self.new_object(&ty, &l);
                    for (n, x) in fields { let v = self.ex(x); let i = all.iter().position(|f| f.0 == *n).unwrap(); let (fl, p) = (self.lt(&all[i].1), self.field(&l, &o, i + 1)); self.store(&fl, &v, &p) }
                    return o;
                }
                let l = self.lt(&ty);
                let mut r = match base { Some(b) => self.ex(b), None => "undef".into() };
                for (n, x) in fields { let v = self.ex(x); let i = all.iter().position(|f| f.0 == *n).unwrap(); let fl = self.lt(&all[i].1); r = self.with(&l, &r, &fl, &v, i) }
                r
            }
            K::New(v) => {
                let o = self.ex(&v[0]);
                if v.len() > 1 { let K::Fn(f, targs) = &v[1].k else { unreachable!() }; let targs = targs.iter().map(|t| self.ct(t)).collect(); let name = self.fn_name(*f, targs); let a = self.args(&v[2..]); let cc = self.cc(); self.set(&format!("call {cc}i8 {name}(ptr {o}{}{a})", if a.is_empty() { "" } else { ", " })); self.after_call() }
                o
            }
            K::Variant(i, args) => {
                if args.is_empty() { return self.plain_variant(*i) }
                let vals: Vec<_> = args.iter().map(|a| { let v = self.ex(a); (self.lt(&a.ty), v) }).collect();
                let l = format!("{{ i64, {} }}", vals.iter().map(|v| v.0.clone()).collect::<Vec<_>>().join(", "));
                let n = self.size_of(&l);
                let p = self.rt("ptr", "alloc", &[("i64", &n)]);
                self.store("i64", &i.to_string(), &p);
                for (k, (vl, v)) in vals.iter().enumerate() { let q = self.field(&l, &p, k + 1); self.store(vl, v, &q) }
                p
            }
            K::Some(x) => { let l = self.lt(&t.ty); let v = self.ex(x); let e = self.lt(&x.ty); self.build(&l, &[("i1".into(), "true".into()), (e, v)]) }
            K::Ok(x) | K::Err(x) => {
                let ok = matches!(t.k, K::Ok(_));
                let l = self.lt(&t.ty);
                let v = self.ex(x);
                let e = self.lt(&x.ty);
                let r = self.with(&l, "zeroinitializer", "i1", &ok.to_string(), 0);
                self.with(&l, &r, &e, &v, if ok { 1 } else { 2 })
            }
            K::IsNil(x) => { let v = self.ex(x); let l = self.lt(&x.ty); let f = self.part(&l, &v, 0); if l == "%any" { self.set(&format!("icmp eq i64 {f}, 0")) } else { self.set(&format!("xor i1 {f}, true")) } }
            K::Unwrap(x, m) => {
                let v = self.ex(x);
                let ty = self.ct(&x.ty);
                let l = self.lt(&ty);
                let f = self.part(&l, &v, 0);
                let bad = if ty == Ty::Any { self.set(&format!("icmp eq i64 {f}, 0")) } else { self.set(&format!("xor i1 {f}, true")) };
                self.trap_if(&bad, m.as_deref().unwrap_or(if matches!(ty, Ty::Res(..)) { "this result is an error" } else { "this value is empty" }), s);
                if ty == Ty::Any { v } else { self.part(&l, &v, 1) }
            }
            K::Coalesce(a, b) => {
                let v = self.ex(a);
                let (al, tl) = (self.lt(&a.ty), self.lt(&t.ty));
                let slot = self.alloca(&tl);
                let f = self.part(&al, &v, 0);
                let has = if al == "%any" { self.set(&format!("icmp ne i64 {f}, 0")) } else { f };
                let (x, y, z) = (self.id("has"), self.id("empty"), self.id("end"));
                self.branch(&has, &x, &y);
                self.label(&x);
                let u = if al == tl { v } else { self.part(&al, &v, 1) };
                self.store(&tl, &u, &slot);
                self.jump(&z);
                self.label(&y);
                self.into(b, &slot, &tl);
                self.label(&z);
                self.load(&tl, &slot)
            }
            K::SafeField(o, name) => {
                let v = self.ex(o);
                let ty = self.ct(&o.ty);
                let (ol, tl) = (self.lt(&ty), self.lt(&t.ty));
                let slot = self.alloca(&tl);
                let f = self.part(&ol, &v, 0);
                let has = if ty == Ty::Any { self.set(&format!("icmp ne i64 {f}, 0")) } else { f };
                let (x, z) = (self.id("has"), self.id("end"));
                self.branch(&has, &x, &z);
                self.label(&x);
                if ty == Ty::Any { let (p, n, a) = (self.spill("%any", &v), self.text(name), self.at(s)); let p = self.rt("ptr", "any_field", &[("ptr", &p), ("ptr", &n), ("i64", "0"), ("ptr", &a)]); let v = self.load("%any", &p); self.store("%any", &v, &slot) }
                else if let Ty::Opt(inner) = &ty { let u = self.part(&ol, &v, 1); let (r, rt) = self.get_field(&u, inner, name, s); let r = if self.lt(&rt) == tl { r } else { let l = self.lt(&rt); self.build(&tl, &[("i1".into(), "true".into()), (l, r)]) }; self.store(&tl, &r, &slot) }
                self.label(&z);
                self.load(&tl, &slot)
            }
            K::Propagate(x) => {
                let v = self.ex(x);
                let ty = self.ct(&x.ty);
                let (l, ret) = (self.lt(&ty), self.lt(&self.f.ret.clone()));
                let f = self.part(&l, &v, 0);
                let (good, bad) = (self.id("good"), self.id("bad"));
                self.branch(&f, &good, &bad);
                self.label(&bad);
                let r = if let Ty::Res(_, e) = &ty { let e = self.lt(e); let u = self.part(&l, &v, 2); self.with(&ret, "zeroinitializer", &e, &u, 2) } else { "zeroinitializer".into() };
                self.unwind_to(0);
                self.line(&format!("ret {ret} {r}"));
                self.label(&good);
                self.part(&l, &v, 1)
            }
            K::Match(v, arms) => {
                let x = self.ex(v);
                let (slot, l) = self.slot(&t.ty);
                let end = self.id("end");
                for a in arms {
                    let next = self.id("arm");
                    self.pattern(&a.pat, &x, &v.ty, &next);
                    if let Some(g) = &a.guard { let g = self.ex(g); let ok = self.id("ok"); self.branch(&g, &ok, &next); self.label(&ok) }
                    self.into(&a.body, &slot, &l);
                    self.jump(&end);
                    self.label(&next);
                }
                if arms.is_empty() || self.ct(&t.ty) == Ty::Unit { self.jump(&end) } else { self.trap("no case of this match fits the value", s) }
                self.label(&end);
                self.load(&l, &slot)
            }
            K::Switch { value, cases, default, fall } => {
                let v = self.ex(value);
                let end = self.id("end");
                let bodies: Vec<String> = cases.iter().map(|_| self.id("case")).collect();
                for (i, (vals, _)) in cases.iter().enumerate() { for x in vals { let y = self.ex(x); let c = self.equal(&v, &y, &value.ty, s); let next = self.id("test"); self.branch(&c, &bodies[i], &next); self.label(&next) } }
                self.jump(default.map_or(&end, |d| &bodies[d]));
                self.f.loops.push(LoopG { label: Some("\0switch".into()), brk: end.clone(), cont: String::new(), slot: None, cleanups: self.f.cleanups.len(), is_switch: true });
                for (i, (_, b)) in cases.iter().enumerate() { if !self.f.closed && !fall { self.jump(&end) } self.label(&bodies[i]); self.ex(b); if !fall { self.jump(&end) } }
                self.f.loops.pop();
                self.label(&end);
                "0".into()
            }
            K::Lambda(i) => self.lambda(*i),
            K::Conv(x) => { let v = self.ex(x); self.conv(&v, &x.ty, &t.ty, s) }
            K::Cast(x) => { let v = self.ex(x); self.cast(&v, &x.ty, &t.ty, s) }
            K::IsType(x, want, bind) => {
                let v = self.ex(x);
                let c = self.is_type(&v, &x.ty, want, s);
                if let Some(b) = bind { let (y, z) = (self.id("is"), self.id("end")); let zero = self.zero(want); self.bind(*b, &zero); self.branch(&c, &y, &z); self.label(&y); let u = self.cast(&v, &x.ty, want, s); self.bind(*b, &u); self.label(&z) }
                c
            }
            K::IsVariant(x, name) => {
                let v = self.ex(x);
                let ty = self.ct(&x.ty);
                let l = self.lt(&ty);
                match &ty {
                    Ty::Res(..) | Ty::Opt(_) => { let f = self.part(&l, &v, 0); if matches!(&**name, "Ok" | "Some") { f } else { self.set(&format!("xor i1 {f}, true")) } }
                    Ty::Adt(i, ..) if let Some(k) = self.cx.ck.adts[*i as usize].variants.iter().position(|v| v.0 == *name) => { let g = self.load("i64", &v); self.set(&format!("icmp eq i64 {g}, {k}")) }
                    _ => { self.problem(format!("{ty} has no variant `{name}`"), s); "false".into() }
                }
            }
            K::Print(x, nl) => {
                let v = self.ex(x);
                let b = self.rt("ptr", "sb_new", &[]);
                self.show(&b, &v, &x.ty, false, s);
                self.rt("void", "sb_print", &[("ptr", &b), ("i64", if *nl { "1" } else { "0" })]);
                "0".into()
            }
            K::ReadLine => { let v = self.rt("ptr", "read_line", &[]); let c = self.set(&format!("icmp ne ptr {v}, null")); self.build("{ i1, ptr }", &[("i1".into(), c), ("ptr".into(), v)]) }
            K::Interp(parts) => { let vals: Vec<V> = parts.iter().map(|p| self.ex(p)).collect(); let b = self.rt("ptr", "sb_new", &[]); for (p, v) in parts.iter().zip(vals) { self.show(&b, &v, &p.ty, false, s) } self.rt("ptr", "sb_done", &[("ptr", &b)]) }
            K::Throw(v) => {
                if let Some(v) = v { let x = self.ex(v); let a = self.conv(&x, &v.ty, &Ty::Any, s); let p = self.spill("%any", &a); self.rt("void", "throw", &[("ptr", &p)]); } else { self.store("i64", "1", "@ling_exc_flag") }
                self.throw_on();
                "undef".into()
            }
            K::Try { body, catches, finally, otherwise } => self.try_of(body, catches, finally, otherwise, &t.ty, s),
            K::Panic(m) => { let m = self.ex(m); let a = self.at(s); self.rt("void", "trap_text", &[("ptr", &m), ("ptr", &a)]); self.line("unreachable"); "undef".into() }
            K::Assert(c, m) => {
                let c = self.ex(c);
                let (bad, ok) = (self.id("trap"), self.id("ok"));
                self.branch(&c, &ok, &bad);
                self.label(&bad);
                match m { Some(m) => { let m = self.ex(m); let a = self.at(s); self.rt("void", "trap_text", &[("ptr", &m), ("ptr", &a)]); self.line("unreachable") } None => self.trap("an assertion is not true", s) }
                self.label(&ok);
                "0".into()
            }
            K::Unreachable => { self.trap("the end of a function was reached without a value", s); "undef".into() }
            K::Likely(c, e) => { let c = self.ex(c); self.decls.insert("declare i1 @llvm.expect.i1(i1, i1)".into()); self.set(&format!("call i1 @llvm.expect.i1(i1 {c}, i1 {e})")) }
            K::SizeOf(ty) => self.size(ty),
            K::Addr(x) => self.place(x, false),
            K::Llvm(text, args) => {
                let vals: Vec<(String, V)> = args.iter().map(|a| { let v = self.ex(a); (self.lt(&a.ty), v) }).collect();
                let l = self.lt(&t.ty);
                let name = self.id("@ir");
                let _ = write!(self.funcs, "define internal {l} {name}({}) alwaysinline {{\n{text}\n}}\n", vals.iter().map(|v| v.0.clone()).collect::<Vec<_>>().join(", "));
                self.set(&format!("call {l} {name}({})", vals.iter().map(|v| format!("{} {}", v.0, v.1)).collect::<Vec<_>>().join(", ")))
            }
        }
    }
    fn size_of(&mut self, l: &str) -> V { let p = self.set(&format!("getelementptr {l}, ptr null, i64 1")); self.set(&format!("ptrtoint ptr {p} to i64")) }
    fn float(&mut self, f: f64, t: &Ty) -> V { match self.ct(t) { Ty::Float(32) => format!("0x{:016X}", (f as f32 as f64).to_bits()), Ty::Float(16) => { let v = format!("0x{:016X}", f.to_bits()); self.set(&format!("fptrunc double {v} to half")) } _ => format!("0x{:016X}", f.to_bits()) } }
    /// The value of a variable that has none yet.
    fn zero(&mut self, t: &Ty) -> V {
        match self.ct(t) {
            Ty::Text => self.text(&"".into()),
            Ty::List(t) => { let n = self.size(&t); self.rt("ptr", "list_new", &[("i64", &n), ("i64", "0")]) }
            _ => "zeroinitializer".into(),
        }
    }
    fn data(&mut self, l: &str) -> V { let p = self.field("{ i64, i64, ptr }", l, 2); self.load("ptr", &p) }
    fn plain_variant(&mut self, i: u32) -> V { let n = format!("@variant{i}"); let d = format!("{n} = private unnamed_addr constant i64 {i}"); if !self.globals.contains(&d) { self.globals += &d; self.globals.push('\n') } n }
    fn any(&mut self, tag: i64, v: &str) -> V { let i = self.set(&format!("ptrtoint ptr {v} to i64")); self.build("%any", &[("i64".into(), tag.to_string()), ("i64".into(), i)]) }

    // ----- fields and items -----

    fn object_type(&mut self, t: &Ty) -> String { let f = self.cx.all_fields(t); let mut l = "{ ptr".to_string(); for f in &f { l += ", "; l += &self.lt(&f.1) } l + " }" }
    fn new_object(&mut self, t: &Ty, l: &str) -> V { let n = self.size_of(l); let o = self.rt("ptr", "alloc", &[("i64", &n)]); let d = self.descriptor(t); self.store("ptr", &d, &o); o }
    fn get_field(&mut self, v: &str, t: &Ty, name: &S, s: Span) -> (V, Ty) {
        let t = self.ct(t);
        if let Ty::Tuple(ts) = &t { let i: usize = name.trim_start_matches('_').parse().unwrap_or(0); let l = self.lt(&t); return (self.part(&l, v, i), ts[i].clone()) }
        let all = self.cx.all_fields(&t);
        let Some(i) = all.iter().position(|f| f.0 == *name) else { self.problem(format!("{t} has no field `{name}`"), s); return ("undef".into(), Ty::Unit) };
        let ft = all[i].1.clone();
        let fl = self.lt(&ft);
        if self.kind(&t) == Some(AdtKind::Class) { let l = self.object_type(&t); let p = self.field(&l, v, i + 1); return (self.load(&fl, &p), ft) }
        let l = self.lt(&t);
        (self.part(&l, v, i), ft)
    }
    fn bounds(&mut self, i: &str, len: &str, s: Span) {
        if !self.cx.lang.conf.bounds { return }
        let c = self.set(&format!("icmp uge i64 {i}, {len}"));
        let (bad, ok) = (self.id("trap"), self.id("ok"));
        self.branch(&c, &bad, &ok);
        self.label(&bad);
        let a = self.at(s);
        self.rt("void", "trap_index", &[("i64", i), ("i64", len), ("ptr", &a)]);
        self.line("unreachable");
        self.label(&ok)
    }
    fn index_value(&mut self, i: &Te) -> V { let v = self.ex(i); let t = self.ct(&i.ty); if t == Ty::Unit { return "0".into() } self.conv(&v, &t, &I64, i.span) }
    fn item(&mut self, o: &str, item: &Ty, i: &str, s: Span) -> V { let len = self.load("i64", o); self.bounds(i, &len, s); let d = self.data(o); let l = self.lt(item); self.set(&format!("getelementptr {l}, ptr {d}, i64 {i}")) }
    fn index(&mut self, o: &Te, i: &Te, res: &Ty, s: Span) -> V {
        let t = self.ct(&o.ty);
        match &t {
            Ty::Text => { let v = self.ex(o); let i = self.index_value(i); let a = self.at(s); self.rt("ptr", "text_at", &[("ptr", &v), ("i64", &i), ("ptr", &a)]) }
            Ty::Adt(..) => { let Some(m) = self.cx.operator_method("Index", &t) else { return "undef".into() }; self.method(o, &m, std::slice::from_ref(i), false, res, s) }
            _ => { let l = self.lt(res); let p = self.item_place(o, i, false, s); self.load(&l, &p) }
        }
    }
    fn item_place(&mut self, o: &Te, i: &Te, make: bool, s: Span) -> V {
        let v = self.ex(o);
        match self.ct(&o.ty) {
            Ty::List(t) => { let i = self.index_value(i); self.item(&v, &t, &i, s) }
            Ty::Ptr(t) => { let i = self.index_value(i); let l = self.lt(&t); self.set(&format!("getelementptr {l}, ptr {v}, i64 {i}")) }
            Ty::Map(k, _) => {
                let kl = self.lt(&k);
                let x = self.ex(i);
                let p = self.spill(&kl, &x);
                if make { return self.rt("ptr", "map_set", &[("ptr", &v), ("ptr", &p)]) }
                let r = self.rt("ptr", "map_get", &[("ptr", &v), ("ptr", &p)]);
                let c = self.set(&format!("icmp eq ptr {r}, null"));
                let (bad, ok) = (self.id("trap"), self.id("ok"));
                self.branch(&c, &bad, &ok);
                self.label(&bad);
                let a = self.at(s);
                self.rt("void", "trap_key", &[("ptr", &v), ("ptr", &p), ("ptr", &a)]);
                self.line("unreachable");
                self.label(&ok);
                r
            }
            Ty::Any => { let x = self.ex(i); let x = self.conv(&x, &i.ty, &Ty::Any, s); let (p, q, a) = (self.spill("%any", &v), self.spill("%any", &x), self.at(s)); self.rt("ptr", "any_item", &[("ptr", &p), ("ptr", &q), ("i64", if make { "1" } else { "0" }), ("ptr", &a)]) }
            t => { self.problem(format!("cannot find an item in {t}"), s); "null".into() }
        }
    }
    /// The address of something that can be assigned to.
    fn place(&mut self, t: &Te, make: bool) -> V {
        match &t.k {
            K::Var(v) => self.place_of(*v),
            K::Field(o, name) => {
                let ty = self.ct(&o.ty);
                if ty == Ty::Any { let v = self.ex(o); let (p, n, a) = (self.spill("%any", &v), self.text(name), self.at(t.span)); return self.rt("ptr", "any_field", &[("ptr", &p), ("ptr", &n), ("i64", if make { "1" } else { "0" }), ("ptr", &a)]) }
                let Some(i) = self.cx.all_fields(&ty).iter().position(|f| f.0 == *name) else { return "null".into() };
                if self.kind(&ty) == Some(AdtKind::Class) { let v = self.ex(o); let l = self.object_type(&ty); return self.field(&l, &v, i + 1) }
                let p = self.place(o, false);
                let l = self.lt(&ty);
                self.field(&l, &p, i)
            }
            K::Index(o, i) => self.item_place(o, i, make, t.span),
            _ => { let v = self.ex(t); let l = self.lt(&t.ty); self.spill(&l, &v) }
        }
    }

    // ----- calls -----

    fn call(&mut self, f: &Te, args: &[Te], res: &Ty, s: Span) -> V {
        let r = self.lt(res);
        if let K::Fn(i, targs) = &f.k {
            let targs: Vec<Ty> = targs.iter().map(|t| self.ct(t)).collect();
            let external = self.cx.ck.funcs[*i].external.clone();
            let name = self.fn_name(*i, targs);
            let a = self.args(args);
            if let Some((_, _, variadic)) = external {
                self.rt("void", "flush", &[]);
                let ret = self.ct(&self.cx.ck.funcs[*i].ret.clone());
                let sig = if variadic { let p = self.cx.ck.funcs[*i].ptys.clone(); format!(" ({}...)", p.iter().map(|t| self.lt(t) + ", ").collect::<String>()) } else { String::new() };
                if ret == Ty::Unit { self.line(&format!("call void{sig} {name}({a})")); return "0".into() }
                return self.set(&format!("call {r}{sig} {name}({a})"));
            }
            let cc = self.cc();
            let v = self.set(&format!("call {cc}{r} {name}({a})"));
            self.after_call();
            return v;
        }
        let c = self.ex(f);
        let vals: Vec<(String, V)> = args.iter().map(|a| { let v = self.ex(a); (self.lt(&a.ty), v) }).collect();
        self.call_closure(&c, &f.ty.clone(), &vals, &r, s)
    }
    fn call_closure(&mut self, c: &str, t: &Ty, vals: &[(String, V)], r: &str, s: Span) -> V {
        let c = if self.ct(t) == Ty::Any { let (p, a) = (self.spill("%any", c), self.at(s)); self.rt("ptr", "any_fn", &[("ptr", &p), ("i64", &vals.len().to_string()), ("ptr", &a)]) } else { c.to_string() };
        let p = self.load("ptr", &c);
        let a: String = vals.iter().map(|v| format!(", {} {}", v.0, v.1)).collect();
        let v = self.set(&format!("call {r} {p}(ptr {c}{a})"));
        self.after_call();
        v
    }
    /// A function as a value: an object with a pointer to code that ignores what it has captured.
    fn fn_value(&mut self, f: FnId, targs: &[Ty], t: &Ty) -> V {
        let targs: Vec<Ty> = targs.iter().map(|t| self.ct(t)).collect();
        let name = self.fn_name(f, targs);
        let key = format!("fn {name}");
        if let Some(h) = self.helpers.get(&key) { return h.clone() }
        let Ty::Fn(ps, r) = self.ct(t) else { return "null".into() };
        let external = self.cx.ck.funcs[f].external.is_some();
        let (rl, w) = (self.lt(&r), self.id("@w"));
        let ls: Vec<String> = ps.iter().map(|p| self.lt(p)).collect();
        let (a, b): (Vec<_>, Vec<_>) = ls.iter().enumerate().map(|(i, l)| (format!(", {l} %a{i}"), format!("{l} %a{i}"))).unzip();
        let cc = if external { "" } else { self.cc() };
        let call = if external && *r == Ty::Unit { format!("  call void {name}({})\n  ret i8 0\n", b.join(", ")) } else { format!("  %r = call {cc}{rl} {name}({})\n  ret {rl} %r\n", b.join(", ")) };
        let _ = write!(self.funcs, "define internal {rl} {w}(ptr %env{}) {{\n{call}}}\n", a.concat());
        let h = self.id("@closure");
        let _ = writeln!(self.globals, "{h} = private unnamed_addr constant {{ ptr, i64 }} {{ ptr {w}, i64 {} }}", ls.len());
        self.helpers.insert(key, h.clone());
        h
    }
    fn lambda(&mut self, i: usize) -> V {
        let lam = self.cx.ck.lams[i].clone();
        let name = self.id("@lambda");
        // what the function needs from outside: the variable itself if it changes, otherwise its value
        let mut caps = vec![];
        for v in &lam.captures {
            let ty = self.cx.ck.vars[*v].ty.clone();
            if self.boxed(*v) { self.place_of(*v); let s = self.f.vars[v].clone(); let b = self.load("ptr", &s); caps.push((*v, "ptr".to_string(), b)) } else { let l = self.lt(&ty); let p = self.place_of(*v); let x = self.load(&l, &p); caps.push((*v, l, x)) }
        }
        let l = format!("{{ ptr, i64{} }}", caps.iter().map(|c| format!(", {}", c.1)).collect::<String>());
        let n = self.size_of(&l);
        let o = self.rt("ptr", "alloc", &[("i64", &n)]);
        self.store("ptr", &name, &o);
        let p = self.field(&l, &o, 1);
        self.store("i64", &lam.params.len().to_string(), &p);
        for (k, (_, cl, x)) in caps.iter().enumerate() { let p = self.field(&l, &o, k + 2); self.store(cl, x, &p) }
        let sub = self.f.sub.clone();
        let old = std::mem::replace(&mut self.f, fg(lam.ret.clone(), sub));
        let mut ps = vec!["ptr %env".to_string()];
        for (k, (v, cl, _)) in caps.iter().enumerate() { let p = self.field(&l, "%env", k + 2); let x = self.load(cl, &p); let s = self.alloca(cl); self.store(cl, &x, &s); self.f.vars.insert(*v, s); }
        for (k, v) in lam.params.iter().enumerate() { let t = self.cx.ck.vars[*v].ty.clone(); ps.push(format!("{} %a{k}", self.lt(&t))); self.bind(*v, &format!("%a{k}")) }
        self.finish(&name, &ps, &lam.body, true);
        self.f = old;
        o
    }
    fn method(&mut self, obj: &Te, name: &S, args: &[Te], parent: bool, res: &Ty, s: Span) -> V {
        let t = self.ct(&obj.ty);
        let r = self.lt(res);
        if t == Ty::Any {
            let v = self.ex(obj);
            let vals: Vec<V> = args.iter().map(|a| self.ex(a)).collect();
            let (p, n, me, a) = (self.spill("%any", &v), self.text(name), self.alloca("ptr"), self.at(s));
            let f = self.rt("ptr", "any_method", &[("ptr", &p), ("ptr", &n), ("i64", &vals.len().to_string()), ("ptr", &me), ("ptr", &a)]);
            let me = self.load("ptr", &me);
            let a: String = vals.iter().map(|v| format!(", %any {v}")).collect();
            let v = self.set(&format!("call {r} {f}(ptr {me}{a})"));
            self.after_call();
            return v;
        }
        if self.cx.field_type(&t, name).is_some() {
            let o = self.ex(obj);
            let (c, ct) = self.get_field(&o, &t, name, s);
            let vals: Vec<(String, V)> = args.iter().map(|a| { let v = self.ex(a); (self.lt(&a.ty), v) }).collect();
            return self.call_closure(&c, &ct, &vals, &r, s);
        }
        let mut o = self.ex(obj);
        let a = self.args(args);
        let a = if a.is_empty() { a } else { format!(", {a}") };
        if self.kind(&t) == Some(AdtKind::Interface) {
            let d = self.load("ptr", &o);
            let n = self.text(name);
            let f = self.rt("ptr", "method", &[("ptr", &d), ("ptr", &n)]);
            let v = self.set(&format!("call {r} {f}(ptr {o}{a})"));
            self.after_call();
            return v;
        }
        let atys: Vec<Ty> = args.iter().map(|a| self.ct(&a.ty)).collect();
        let Some((name2, at, rt)) = self.resolve(&t, name, &atys, res) else { self.problem(format!("{t} has no method `{name}`"), s); return "undef".into() };
        if self.kind(&t) == Some(AdtKind::Class) && !parent && let Some(slot) = self.slot_of(&t, name) && self.overridden(&t, name) {
            let d = self.load("ptr", &o);
            let p = self.set(&format!("getelementptr {{ ptr, ptr, i64, ptr, i64, ptr, [0 x ptr] }}, ptr {d}, i32 0, i32 6, i64 {slot}"));
            let f = self.load("ptr", &p);
            let v = self.set(&format!("call {r} {f}(ptr {o}{a})"));
            self.after_call();
            return v;
        }
        let ol = self.lt(&at);
        if self.lt(&t) != ol { o = self.conv(&o, &t, &at, s) }
        let (cc, rl) = (self.cc(), self.lt(&rt));
        let v = self.set(&format!("call {cc}{rl} {name2}({ol} {o}{a})"));
        self.after_call();
        self.conv(&v, &rt, res, s)
    }
    /// The compiled function for a method, given the exact types: its name, the type of the receiver, and its result.
    fn resolve(&mut self, t: &Ty, name: &str, args: &[Ty], res: &Ty) -> Option<(V, Ty, Ty)> {
        let (f, at) = self.cx.find_method(t, name)?;
        let from = self.cx.ck.pending.len();
        let (ft, targs) = self.cx.method_instance(f, t, &at).ok()?;
        let Ty::Fn(p, r) = ft else { return None };
        for (a, b) in args.iter().zip(p.iter()) { self.cx.try_unify(a, b); }
        let want = self.ct(res);
        if want != Ty::Unit { self.cx.try_unify(&r, &want); }
        let _ = self.cx.guess(from);
        self.cx.ck.pending.truncate(from);
        let targs = targs.iter().map(|t| self.ct(t)).collect();
        let rt = self.ct(&r);
        Some((self.fn_name(f, targs), at, rt))
    }

    // ----- classes -----

    /// Methods in the order of the table: those of the parent first.
    fn table(&self, t: &Ty) -> Vec<S> {
        let Ty::Adt(i, ..) = t else { return vec![] };
        let mut v = match self.cx.parent_of(t) { Some(p) => self.table(&p), None => vec![] };
        for (n, f) in &self.cx.ck.adts[*i as usize].methods { let x = &self.cx.ck.funcs[*f]; if !v.contains(n) && !x.owner.is_some_and(|o| o.1) { v.push(n.clone()) } }
        v
    }
    fn slot_of(&self, t: &Ty, name: &str) -> Option<usize> { self.table(t).iter().position(|n| **n == *name) }
    /// Whether an object of this type may have a different version of the method.
    fn overridden(&self, t: &Ty, name: &str) -> bool {
        let Ty::Adt(i, ..) = t else { return false };
        let below = |mut j: u32| loop { match &self.cx.ck.adts[j as usize].parent { Some(Ty::Adt(p, ..)) => { if p == i { return true } j = *p } _ => return false } };
        self.cx.ck.adts.iter().enumerate().any(|(j, a)| a.methods.iter().any(|m| *m.0 == *name) && below(j as u32))
    }
    /// Constant data about a type: its name, parent, fields and methods.
    fn descriptor(&mut self, t: &Ty) -> V {
        let t = self.ct(t);
        let key = format!("desc {t:?}");
        if let Some(d) = self.helpers.get(&key) { return d.clone() }
        let name = self.id("@desc");
        self.helpers.insert(key, name.clone());
        let class = self.kind(&t) == Some(AdtKind::Class);
        let parent = match self.cx.parent_of(&t) { Some(p) if class => self.descriptor(&p), _ => "null".into() };
        let tn = self.text(&t.to_string().as_str().into());
        let mut fs = vec![];
        if class { let l = self.object_type(&t); for (i, f) in self.cx.all_fields(&t).iter().enumerate() { let n = self.text(&f.0); if self.ct(&f.1) == Ty::Any { fs.push(format!("{{ ptr, i64 }} {{ ptr {n}, i64 ptrtoint (ptr getelementptr ({l}, ptr null, i32 0, i32 {}) to i64) }}", i + 1)) } } }
        // methods that can be found by name: all that are not generic
        let mut names = self.table(&t);
        let h = head(&t);
        for (x, i) in self.cx.ck.implemented.clone() { if x == h { for (n, _) in self.cx.ck.adts[i as usize].methods.clone() { if !names.contains(&n) { names.push(n) } } } }
        if !class { for (k, _) in self.cx.ck.methods.clone() { if k.0 == h && !names.contains(&k.1) { names.push(k.1) } } }
        names.sort_by_key(|n| self.slot_of(&t, n).unwrap_or(usize::MAX));
        let (mut ms, mut vt) = (vec![], vec![]);
        for n in &names {
            let w = self.wrapper(&t, n);
            if class && self.slot_of(&t, n).is_some() { vt.push(format!("ptr {}", w.as_ref().map_or("null", |w| &w.0))) }
            if let Some((w, k)) = w { let x = self.text(n); ms.push(format!("{{ ptr, ptr, i64 }} {{ ptr {x}, ptr {w}, i64 {k} }}")) }
        }
        let (fa, ma) = (self.id("@fields"), self.id("@methods"));
        let _ = writeln!(self.globals, "{fa} = private unnamed_addr constant [{} x {{ ptr, i64 }}] [{}]", fs.len(), fs.join(", "));
        let _ = writeln!(self.globals, "{ma} = private unnamed_addr constant [{} x {{ ptr, ptr, i64 }}] [{}]", ms.len(), ms.join(", "));
        let _ = writeln!(self.globals, "{name} = private unnamed_addr constant {{ ptr, ptr, i64, ptr, i64, ptr, [{} x ptr] }} {{ ptr {tn}, ptr {parent}, i64 {}, ptr {fa}, i64 {}, ptr {ma}, [{} x ptr] [{}] }}", vt.len(), fs.len(), ms.len(), vt.len(), vt.join(", "));
        name
    }
    /// A version of a method that takes the object as a pointer, for calls that go through a table.
    fn wrapper(&mut self, t: &Ty, name: &S) -> Option<(V, usize)> {
        let (f, at) = self.cx.find_method(t, name)?;
        if self.cx.ck.funcs[f].is_abstract { return None }
        let (ft, targs) = self.cx.method_instance(f, t, &at).ok()?;
        let Ty::Fn(p, r) = ft else { return None };
        // a method with type parameters of its own has no single version
        let own = self.cx.ck.funcs[f].scheme.params.len() > targs.iter().filter(|t| !matches!(self.cx.shallow(t), Ty::Var(_))).count();
        if own { return None }
        let targs = targs.iter().map(|t| self.ct(t)).collect();
        let name = self.fn_name(f, targs);
        let class = self.kind(t) == Some(AdtKind::Class);
        let w = self.id("@m");
        let (rl, ls) = (self.lt(&r), p.iter().map(|p| self.lt(p)).collect::<Vec<_>>());
        let a: String = ls.iter().enumerate().map(|(i, l)| format!(", {l} %a{i}")).collect();
        let me = self.lt(t);
        let load = if class { "  %self = getelementptr i8, ptr %o, i64 0\n".to_string() } else { format!("  %p = getelementptr {{ ptr, {me} }}, ptr %o, i32 0, i32 1\n  %self = load {me}, ptr %p\n") };
        let cc = self.cc();
        let _ = write!(self.funcs, "define internal {rl} {w}(ptr %o{a}) {{\n{load}  %r = call {cc}{rl} {name}({me} %self{a})\n  ret {rl} %r\n}}\n");
        Some((w, ls.len()))
    }

    // ----- operators -----

    fn bin(&mut self, op: &str, x: &str, xt: &Ty, y: &str, yt: &Ty, s: Span) -> (V, Ty) {
        let (k, how) = op.split_once(':').unwrap_or((op, ""));
        let (a, b) = (self.ct(xt), self.ct(yt));
        if a == Ty::Any || b == Ty::Any {
            let (x, y) = (self.conv(x, &a, &Ty::Any, s), self.conv(y, &b, &Ty::Any, s));
            let (p, q) = (self.spill("%any", &x), self.spill("%any", &y));
            if matches!(k, "Eq" | "Ne" | "Same") { let r = self.rt("i64", "any_eq", &[("ptr", &p), ("ptr", &q)]); return (self.set(&format!("icmp {} i64 {r}, 0", if k == "Ne" { "eq" } else { "ne" })), Ty::Bool) }
            let n = ["Add", "Sub", "Mul", "Div", "FloorDiv", "Rem", "Mod", "Pow", "Lt", "Le", "Gt", "Ge", "BitAnd", "BitOr", "BitXor", "Shl", "Shr"].iter().position(|o| *o == k || (k == "Concat" && *o == "Add")).unwrap_or(16);
            let flags = self.cx.lang.conf.floor as i32 + if self.cx.lang.conf.overflow == Overflow::Wrap || how == "wrap" { 2 } else { 0 };
            let (o, at) = (self.alloca("%any"), self.at(s));
            self.rt("void", "any_op", &[("i64", &n.to_string()), ("ptr", &p), ("ptr", &q), ("ptr", &o), ("i64", &flags.to_string()), ("ptr", &at)]);
            let r = self.load("%any", &o);
            if is_cmp(k) { let b = self.part("%any", &r, 1); return (self.set(&format!("trunc i64 {b} to i1")), Ty::Bool) }
            return (r, Ty::Any);
        }
        if matches!(a, Ty::Adt(..)) && let Some(m) = self.cx.operator_method(k, &a) {
            let Some((name, at, rt)) = self.resolve(&a, &m, std::slice::from_ref(&b), &Ty::Unit) else { return ("undef".into(), Ty::Bool) };
            let (al, bl, rl, cc) = (self.lt(&at), self.lt(&b), self.lt(&rt), self.cc());
            let r = self.set(&format!("call {cc}{rl} {name}({al} {x}, {bl} {y})"));
            self.after_call();
            return if k == "Ne" && rt == Ty::Bool { (self.set(&format!("xor i1 {r}, true")), Ty::Bool) } else { (r, rt) };
        }
        // both sides get the same type first
        let keeps = a == b || matches!(k, "Shl" | "Shr" | "UShr") || (k == "Mul" && a == Ty::Text);
        let t = if !keeps && self.cx.converts(&a, &b) { b.clone() } else { a.clone() };
        let x = self.conv(x, &a, &t, s);
        let y = if (k == "Mul" && t == Ty::Text) || (matches!(t, Ty::Ptr(_)) && b.is_int()) { self.conv(y, &b, &I64, s) } else if a != b && t.is_int() && b.is_int() { self.cast(y, &b, &t, s) } else { self.conv(y, &b, &t, s) };
        let l = self.lt(&t);
        match k {
            "Eq" => return (self.equal(&x, &y, &t, s), Ty::Bool),
            "Ne" => { let r = self.equal(&x, &y, &t, s); return (self.set(&format!("xor i1 {r}, true")), Ty::Bool) }
            "Same" if l == "ptr" && t != Ty::Text => return (self.set(&format!("icmp eq ptr {x}, {y}")), Ty::Bool),
            "Same" => return (self.equal(&x, &y, &t, s), Ty::Bool),
            "Lt" | "Le" | "Gt" | "Ge" => {
                let c = k.to_lowercase();
                let r = match &t {
                    Ty::Text => { let r = self.rt("i64", "text_cmp", &[("ptr", &x), ("ptr", &y)]); self.set(&format!("icmp s{c} i64 {r}, 0")) }
                    Ty::Float(_) => self.set(&format!("fcmp o{c} {l} {x}, {y}")),
                    t => { let g = if self.signed(t) { 's' } else { 'u' }; self.set(&format!("icmp {g}{c} {l} {x}, {y}")) }
                };
                return (r, Ty::Bool);
            }
            _ => {}
        }
        let r = match (&t, k) {
            (Ty::Text, "Mul") => self.rt("ptr", "text_repeat", &[("ptr", &x), ("i64", &y)]),
            (Ty::Text, _) => self.rt("ptr", "text_concat", &[("ptr", &x), ("ptr", &y)]),
            (Ty::List(i), _) => { let n = self.size(i); self.rt("ptr", "list_concat", &[("ptr", &x), ("ptr", &y), ("i64", &n)]) }
            (Ty::Ptr(i), _) => { let i = self.lt(i); let y = if k == "Sub" { self.set(&format!("sub i64 0, {y}")) } else { y }; self.set(&format!("getelementptr {i}, ptr {x}, i64 {y}")) }
            (Ty::Float(b), _) => match k {
                "Add" | "Sub" | "Mul" | "Div" | "Rem" => self.set(&format!("f{} {l} {x}, {y}", k.to_lowercase())),
                "Pow" => { let n = format!("@llvm.pow.f{b}"); self.decls.insert(format!("declare {l} {n}({l}, {l})")); self.set(&format!("call {l} {n}({l} {x}, {l} {y})")) }
                _ => { let q = self.set(&format!("fdiv {l} {x}, {y}")); let n = format!("@llvm.floor.f{b}"); self.decls.insert(format!("declare {l} {n}({l})")); let q = self.set(&format!("call {l} {n}({l} {q})")); if k == "FloorDiv" { q } else { let m = self.set(&format!("fmul {l} {q}, {y}")); self.set(&format!("fsub {l} {x}, {m}")) } }
            },
            (_, k) => { let name = if how.is_empty() { k.to_string() } else { format!("{k}:{how}") }; self.arith(&name, &x, &y, &t, s) }
        };
        (r, t)
    }
    /// Arithmetic with whole numbers.
    fn arith(&mut self, op: &str, x: &str, y: &str, t: &Ty, s: Span) -> V {
        let (k, how) = op.split_once(':').unwrap_or((op, ""));
        let l = self.lt(t);
        let (bits, sg) = match self.ct(t) { Ty::Int(b, s) => (b, s), Ty::Bool => (1, false), _ => (64, true) };
        let conf = &self.cx.lang.conf;
        let how = match how { "wrap" => Overflow::Wrap, "trap" => Overflow::Trap, "saturate" => Overflow::Saturate, "undefined" => Overflow::Undefined, _ => if sg { conf.overflow } else { conf.overflow_unsigned } };
        let floor = conf.floor;
        let c = if sg { 's' } else { 'u' };
        match k {
            "Add" | "Sub" | "Mul" => {
                let i = k.to_lowercase();
                match how {
                    Overflow::Wrap => self.set(&format!("{i} {l} {x}, {y}")),
                    Overflow::Undefined => self.set(&format!("{i} n{c}w {l} {x}, {y}")),
                    Overflow::Saturate if k != "Mul" => { let n = format!("@llvm.{c}{i}.sat.{l}"); self.decls.insert(format!("declare {l} {n}({l}, {l})")); self.set(&format!("call {l} {n}({l} {x}, {l} {y})")) }
                    _ => { let n = format!("@llvm.{c}{i}.with.overflow.{l}"); self.decls.insert(format!("declare {{ {l}, i1 }} {n}({l}, {l})")); let p = self.set(&format!("call {{ {l}, i1 }} {n}({l} {x}, {l} {y})")); let pt = format!("{{ {l}, i1 }}"); let o = self.part(&pt, &p, 1); self.trap_if(&o, "the result of a calculation is too large", s); self.part(&pt, &p, 0) }
                }
            }
            "Div" | "FloorDiv" | "Rem" | "Mod" => {
                let z = self.set(&format!("icmp eq {l} {y}, 0"));
                self.trap_if(&z, "division by zero", s);
                if !sg { return self.set(&format!("u{} {l} {x}, {y}", if k.ends_with("Div") { "div" } else { "rem" })) }
                // the smallest number divided by -1 does not fit; the processor would stop there
                let m = self.set(&format!("icmp eq {l} {y}, -1"));
                let d = self.set(&format!("select i1 {m}, {l} 1, {l} {y}"));
                let (q, r) = (self.set(&format!("sdiv {l} {x}, {d}")), self.set(&format!("srem {l} {x}, {d}")));
                let n = self.set(&format!("sub {l} 0, {x}"));
                let q = self.set(&format!("select i1 {m}, {l} {n}, {l} {q}"));
                if k == "Rem" || (k == "Div" && !floor) { return if k == "Rem" { r } else { q } }
                let (a, b) = (self.set(&format!("xor {l} {r}, {y}")), self.set(&format!("icmp ne {l} {r}, 0")));
                let a = self.set(&format!("icmp slt {l} {a}, 0"));
                let off = self.set(&format!("and i1 {a}, {b}"));
                let off = self.set(&format!("zext i1 {off} to {l}"));
                if k == "Mod" { let w = self.set(&format!("mul {l} {off}, {y}")); self.set(&format!("add {l} {r}, {w}")) } else { self.set(&format!("sub {l} {q}, {off}")) }
            }
            "Pow" => { let (a, b) = (self.cast(x, t, &I64, s), self.cast(y, t, &I64, s)); let at = self.at(s); let r = self.rt("i64", "ipow", &[("i64", &a), ("i64", &b), ("ptr", &at)]); self.cast(&r, &I64, t, s) }
            "BitAnd" | "BitOr" | "BitXor" => self.set(&format!("{} {l} {x}, {y}", k[3..].to_lowercase())),
            "Shl" | "Shr" | "UShr" => { let y = self.set(&format!("and {l} {y}, {}", bits - 1)); let i = match k { "Shl" => "shl", "Shr" if sg => "ashr", _ => "lshr" }; self.set(&format!("{i} {l} {x}, {y}")) }
            _ => { self.problem(format!("not implemented yet: `{k}` for {}", self.ct(t)), s); "undef".into() }
        }
    }
    fn equal(&mut self, x: &str, y: &str, t: &Ty, s: Span) -> V {
        let t = self.ct(t);
        let l = self.lt(&t);
        match &t {
            Ty::Unit => "true".into(),
            Ty::Int(..) | Ty::Bool | Ty::Char | Ty::Ptr(_) | Ty::Fn(..) => self.set(&format!("icmp eq {l} {x}, {y}")),
            Ty::Float(_) => self.set(&format!("fcmp oeq {l} {x}, {y}")),
            Ty::Text => { let r = self.rt("i64", "text_eq", &[("ptr", x), ("ptr", y)]); self.set(&format!("icmp ne i64 {r}, 0")) }
            Ty::Any => { let (p, q) = (self.spill("%any", x), self.spill("%any", y)); let r = self.rt("i64", "any_eq", &[("ptr", &p), ("ptr", &q)]); self.set(&format!("icmp ne i64 {r}, 0")) }
            Ty::Adt(..) if matches!(self.kind(&t), Some(AdtKind::Class | AdtKind::Interface)) => self.set(&format!("icmp eq ptr {x}, {y}")),
            _ => { let f = self.helper("eq", &t, s); self.set(&format!("call i1 {f}({l} {x}, {l} {y})")) }
        }
    }
    /// A function that compares or shows all values of one type.
    fn helper(&mut self, what: &str, t: &Ty, s: Span) -> V {
        let key = format!("{what} {t:?}");
        if let Some(h) = self.helpers.get(&key) { return h.clone() }
        let name = self.id(&format!("@{what}"));
        self.helpers.insert(key, name.clone());
        let l = self.lt(t);
        let eq = what == "eq";
        let sub = self.f.sub.clone();
        let old = std::mem::replace(&mut self.f, fg(if eq { Ty::Bool } else { Ty::Unit }, sub));
        if eq { self.eq_body(t, s) } else { self.show_body(t, s); self.line("ret i8 0") }
        let f = std::mem::replace(&mut self.f, old);
        let _ = write!(self.funcs, "define internal {} {name}({}) {{\nentry:\n{}{}{}}}\n", if eq { "i1" } else { "i8" }, if eq { format!("{l} %x, {l} %y") } else { format!("ptr %sb, {l} %x") }, f.allocas, f.body, if f.closed { "" } else { "  unreachable\n" });
        name
    }
    fn all_equal(&mut self, l: &str, x: &str, y: &str, parts: &[(usize, Ty)], s: Span) {
        for (i, t) in parts { let (a, b) = (self.part(l, x, *i), self.part(l, y, *i)); let c = self.equal(&a, &b, t, s); let (no, ok) = (self.id("no"), self.id("ok")); self.branch(&c, &ok, &no); self.label(&no); self.line("ret i1 false"); self.label(&ok) }
        self.line("ret i1 true")
    }
    fn eq_body(&mut self, t: &Ty, s: Span) {
        let l = self.lt(t);
        match t {
            Ty::Tuple(v) => { let p: Vec<_> = v.iter().cloned().enumerate().collect(); self.all_equal(&l, "%x", "%y", &p, s) }
            Ty::Range(e) => { let p: Vec<_> = (0..3).map(|i| (i, (**e).clone())).chain([(3, Ty::Bool)]).collect(); self.all_equal(&l, "%x", "%y", &p, s) }
            Ty::Opt(_) | Ty::Res(..) => {
                let (a, b) = (self.part(&l, "%x", 0), self.part(&l, "%y", 0));
                let c = self.set(&format!("icmp eq i1 {a}, {b}"));
                let (same, no, one, two) = (self.id("same"), self.id("no"), self.id("one"), self.id("two"));
                self.branch(&c, &same, &no);
                self.label(&no); self.line("ret i1 false");
                self.label(&same); self.branch(&a, &one, &two);
                self.label(&one);
                let (x, y) = match t { Ty::Opt(x) => (x, None), Ty::Res(x, y) => (x, Some(y)), _ => unreachable!() };
                self.all_equal(&l, "%x", "%y", &[(1, (**x).clone())], s);
                self.label(&two);
                match y { Some(y) => self.all_equal(&l, "%x", "%y", &[(2, (**y).clone())], s), None => self.line("ret i1 true") }
            }
            Ty::List(e) => {
                let (a, b) = (self.load("i64", "%x"), self.load("i64", "%y"));
                let c = self.set(&format!("icmp eq i64 {a}, {b}"));
                let (go, no, yes) = (self.id("go"), self.id("no"), self.id("yes"));
                self.branch(&c, &go, &no);
                self.label(&no); self.line("ret i1 false");
                self.label(&yes); self.line("ret i1 true");
                self.label(&go);
                let el = self.lt(e);
                self.count(&a, |g, i| {
                    let (d, k) = (g.data("%x"), g.data("%y"));
                    let (p, q) = (g.set(&format!("getelementptr {el}, ptr {d}, i64 {i}")), g.set(&format!("getelementptr {el}, ptr {k}, i64 {i}")));
                    let (p, q) = (g.load(&el, &p), g.load(&el, &q));
                    let c = g.equal(&p, &q, e, s);
                    let ok = g.id("ok");
                    g.branch(&c, &ok, &no);
                    g.label(&ok)
                });
                self.jump(&yes)
            }
            Ty::Adt(i, _, args) if self.kind(t) == Some(AdtKind::Enum) => {
                let a = self.cx.ck.adts[*i as usize].clone();
                let (x, y) = (self.load("i64", "%x"), self.load("i64", "%y"));
                let c = self.set(&format!("icmp eq i64 {x}, {y}"));
                let (same, no, yes) = (self.id("same"), self.id("no"), self.id("yes"));
                self.branch(&c, &same, &no);
                self.label(&no); self.line("ret i1 false");
                self.label(&same);
                let labels: Vec<_> = a.variants.iter().map(|_| self.id("v")).collect();
                let table: String = labels.iter().enumerate().map(|(k, l)| format!("i64 {k}, label %{l} ")).collect();
                self.line(&format!("switch i64 {x}, label %{yes} [ {table}]"));
                for (k, (_, fs)) in a.variants.iter().enumerate() {
                    self.label(&labels[k]);
                    if fs.is_empty() { self.line("ret i1 true"); continue }
                    let ts: Vec<Ty> = fs.iter().map(|f| self.cx.subst(&f.1, &a.params, args)).collect();
                    let vl = self.variant_type(&ts);
                    let (p, q) = (self.load(&vl, "%x"), self.load(&vl, "%y"));
                    let parts: Vec<_> = ts.into_iter().enumerate().map(|(i, t)| (i + 1, t)).collect();
                    self.all_equal(&vl, &p, &q, &parts, s)
                }
                self.label(&yes); self.line("ret i1 true")
            }
            Ty::Adt(..) => { let p: Vec<_> = self.cx.all_fields(t).into_iter().map(|f| f.1).enumerate().collect(); self.all_equal(&l, "%x", "%y", &p, s) }
            t => { self.problem(format!("{t} cannot be compared"), s); self.line("ret i1 false") }
        }
    }
    fn variant_type(&mut self, ts: &[Ty]) -> String { format!("{{ i64, {} }}", ts.iter().map(|t| self.lt(t)).collect::<Vec<_>>().join(", ")) }
    /// A loop from 0 to `n`.
    fn count(&mut self, n: &str, body: impl FnOnce(&mut Self, &str)) {
        let i = self.alloca("i64");
        self.store("i64", "0", &i);
        let (top, b, end) = (self.id("loop"), self.id("body"), self.id("end"));
        self.label(&top);
        let k = self.load("i64", &i);
        let c = self.set(&format!("icmp slt i64 {k}, {n}"));
        self.branch(&c, &b, &end);
        self.label(&b);
        body(self, &k);
        let k = self.set(&format!("add i64 {k}, 1"));
        self.store("i64", &k, &i);
        self.jump(&top);
        self.label(&end)
    }

    // ----- values as text -----

    fn put(&mut self, sb: &str, s: &str) { let c = self.cstr(s); self.rt("void", "sb_c", &[("ptr", sb), ("ptr", &c)]); }
    /// Adds a value to a text. Texts inside lists and records are shown with quotes.
    fn show(&mut self, sb: &str, v: &str, t: &Ty, inside: bool, s: Span) {
        let t = self.ct(t);
        let l = self.lt(&t);
        match &t {
            Ty::Int(b, sg) => { let (f, x) = if *sg { ("sb_int", "sext") } else { ("sb_uint", "zext") }; let v = if *b == 64 { v.to_string() } else if *b < 64 { self.set(&format!("{x} {l} {v} to i64")) } else { self.set(&format!("trunc {l} {v} to i64")) }; self.rt("void", f, &[("ptr", sb), ("i64", &v)]); }
            Ty::Float(b) => { let v = if *b == 64 { v.to_string() } else { self.set(&format!("fpext {l} {v} to double")) }; self.rt("void", if *b < 64 { "sb_single" } else { "sb_float" }, &[("ptr", sb), ("double", &v)]); }
            Ty::Bool => { let (a, b) = (self.cstr("true"), self.cstr("false")); let c = self.set(&format!("select i1 {v}, ptr {a}, ptr {b}")); self.rt("void", "sb_c", &[("ptr", sb), ("ptr", &c)]); }
            Ty::Char => { self.rt("void", "sb_char", &[("ptr", sb), ("i32", v)]); }
            Ty::Text => { self.rt("void", if inside { "sb_quoted" } else { "sb_text" }, &[("ptr", sb), ("ptr", v)]); }
            Ty::CStr => { self.rt("void", "sb_c", &[("ptr", sb), ("ptr", v)]); }
            Ty::Any => { let p = self.spill("%any", v); self.rt("void", "any_show", &[("ptr", sb), ("ptr", &p), ("i64", if inside { "1" } else { "0" })]); }
            Ty::Unit => self.put(sb, "nothing"),
            Ty::Fn(..) => self.put(sb, "<function>"),
            Ty::Ptr(_) => self.put(sb, "<pointer>"),
            Ty::Adt(..) if matches!(self.kind(&t), Some(AdtKind::Class | AdtKind::Interface)) => { let a = self.any(8, v); let p = self.spill("%any", &a); self.rt("void", "any_show", &[("ptr", sb), ("ptr", &p), ("i64", "0")]); }
            _ => { let f = self.helper("show", &t, s); self.set(&format!("call i8 {f}(ptr {sb}, {l} {v})")); }
        }
    }
    fn show_body(&mut self, t: &Ty, s: Span) {
        let l = self.lt(t);
        let sb = "%sb";
        match t {
            Ty::Tuple(v) => { self.put(sb, "("); for (i, t) in v.iter().enumerate() { if i > 0 { self.put(sb, ", ") } let x = self.part(&l, "%x", i); self.show(sb, &x, t, true, s) } self.put(sb, ")") }
            Ty::Opt(t) => { let c = self.part(&l, "%x", 0); let (a, b, e) = (self.id("some"), self.id("none"), self.id("end")); self.branch(&c, &a, &b); self.label(&a); self.put(sb, "Some("); let x = self.part(&l, "%x", 1); self.show(sb, &x, t, true, s); self.put(sb, ")"); self.jump(&e); self.label(&b); self.put(sb, "None"); self.label(&e) }
            Ty::Res(p, q) => { let c = self.part(&l, "%x", 0); let (a, b, e) = (self.id("ok"), self.id("err"), self.id("end")); self.branch(&c, &a, &b); for (lb, n, i, t) in [(a, "Ok(", 1, p), (b, "Err(", 2, q)] { self.label(&lb); self.put(sb, n); let x = self.part(&l, "%x", i); self.show(sb, &x, t, true, s); self.put(sb, ")"); self.jump(&e) } self.label(&e) }
            Ty::Range(t) => { let (a, b, i) = (self.part(&l, "%x", 0), self.part(&l, "%x", 1), self.part(&l, "%x", 3)); self.show(sb, &a, t, true, s); let (p, q) = (self.cstr("..="), self.cstr("..")); let c = self.set(&format!("select i1 {i}, ptr {p}, ptr {q}")); self.rt("void", "sb_c", &[("ptr", sb), ("ptr", &c)]); self.show(sb, &b, t, true, s) }
            Ty::List(t) => {
                self.put(sb, "[");
                let n = self.load("i64", "%x");
                let el = self.lt(t);
                self.count(&n, |g, i| { g.comma(i); let d = g.data("%x"); let p = g.set(&format!("getelementptr {el}, ptr {d}, i64 {i}")); let v = g.load(&el, &p); g.show(sb, &v, t, true, s) });
                self.put(sb, "]")
            }
            Ty::Map(k, v) => {
                self.put(sb, "{");
                let (kl, vl, ks) = (self.lt(k), self.lt(v), self.size(k));
                let n = self.load("i64", "%x");
                let pos = self.alloca("i64");
                self.count(&n, |g, i| { g.comma(i); let p = g.rt("ptr", "map_next", &[("ptr", "%x"), ("ptr", &pos)]); let x = g.load(&kl, &p); g.show(sb, &x, k, true, s); g.put(sb, ": "); let q = g.set(&format!("getelementptr i8, ptr {p}, i64 {ks}")); let x = g.load(&vl, &q); g.show(sb, &x, v, true, s) });
                self.put(sb, "}")
            }
            Ty::Adt(i, _, args) if self.kind(t) == Some(AdtKind::Enum) => {
                let a = self.cx.ck.adts[*i as usize].clone();
                let x = self.load("i64", "%x");
                let end = self.id("end");
                let labels: Vec<_> = a.variants.iter().map(|_| self.id("v")).collect();
                let table: String = labels.iter().enumerate().map(|(k, l)| format!("i64 {k}, label %{l} ")).collect();
                self.line(&format!("switch i64 {x}, label %{end} [ {table}]"));
                for (k, (n, fs)) in a.variants.iter().enumerate() {
                    self.label(&labels[k]);
                    self.put(sb, n);
                    if !fs.is_empty() {
                        let ts: Vec<Ty> = fs.iter().map(|f| self.cx.subst(&f.1, &a.params, args)).collect();
                        let vl = self.variant_type(&ts);
                        self.put(sb, "(");
                        for (j, t) in ts.iter().enumerate() { if j > 0 { self.put(sb, ", ") } let (p, el) = (self.field(&vl, "%x", j + 1), self.lt(t)); let v = self.load(&el, &p); self.show(sb, &v, t, true, s) }
                        self.put(sb, ")")
                    }
                    self.jump(&end)
                }
                self.label(&end)
            }
            Ty::Adt(_, n, _) => {
                self.put(sb, &format!("{n} {{ "));
                for (i, f) in self.cx.all_fields(t).into_iter().enumerate() { self.put(sb, &format!("{}{}: ", if i > 0 { ", " } else { "" }, f.0)); let x = self.part(&l, "%x", i); self.show(sb, &x, &f.1, true, s) }
                self.put(sb, " }")
            }
            _ => {}
        }
    }
    fn comma(&mut self, i: &str) { let (a, b) = (self.cstr(""), self.cstr(", ")); let c = self.set(&format!("icmp eq i64 {i}, 0")); let p = self.set(&format!("select i1 {c}, ptr {a}, ptr {b}")); self.rt("void", "sb_c", &[("ptr", "%sb"), ("ptr", &p)]); }

    // ----- conversions -----

    fn conv(&mut self, v: &str, from: &Ty, to: &Ty, s: Span) -> V {
        let (a, b) = (self.ct(from), self.ct(to));
        if a == b || b == Ty::Unit || a == Ty::Unit && b != Ty::Any { return v.into() }
        let (al, bl) = (self.lt(&a), self.lt(&b));
        match (&a, &b) {
            (_, Ty::Any) => {
                let raw = |g: &mut Self, tag: i64, x: String| g.build("%any", &[("i64".into(), tag.to_string()), ("i64".into(), x)]);
                match &a {
                    Ty::Unit => "zeroinitializer".into(),
                    Ty::Bool => { let x = self.set(&format!("zext i1 {v} to i64")); raw(self, 1, x) }
                    Ty::Int(..) => { let x = self.cast(v, &a, &I64, s); raw(self, 2, x) }
                    Ty::Float(_) => { let x = self.cast(v, &a, &Ty::Float(64), s); let x = self.set(&format!("bitcast double {x} to i64")); raw(self, 3, x) }
                    Ty::Char => { let x = self.set(&format!("zext i32 {v} to i64")); raw(self, 9, x) }
                    Ty::Text => self.any(4, v),
                    Ty::List(t) if **t == Ty::Any => self.any(5, v),
                    Ty::List(t) => {
                        // a list with items of one type becomes a list of dynamic values
                        let n = self.load("i64", v);
                        let r = self.rt("ptr", "list_new", &[("i64", "16"), ("i64", &n)]);
                        let (el, x, y) = (self.lt(t), v.to_string(), r.clone());
                        self.count(&n, |g, i| { let d = g.data(&x); let p = g.set(&format!("getelementptr {el}, ptr {d}, i64 {i}")); let e = g.load(&el, &p); let e = g.conv(&e, t, &Ty::Any, s); let d = g.data(&y); let p = g.set(&format!("getelementptr %any, ptr {d}, i64 {i}")); g.store("%any", &e, &p) });
                        self.any(5, &r)
                    }
                    Ty::Map(k, x) if **k == Ty::Any && **x == Ty::Any => self.any(6, v),
                    Ty::Fn(..) => self.any(7, v),
                    Ty::Opt(t) => {
                        let slot = self.alloca("%any");
                        let c = self.part(&al, v, 0);
                        let (y, e) = (self.id("some"), self.id("end"));
                        self.branch(&c, &y, &e);
                        self.label(&y);
                        let x = self.part(&al, v, 1);
                        let x = self.conv(&x, t, &Ty::Any, s);
                        self.store("%any", &x, &slot);
                        self.label(&e);
                        self.load("%any", &slot)
                    }
                    Ty::Adt(..) if self.kind(&a) == Some(AdtKind::Class) => self.any(8, v),
                    Ty::Range(t) => {
                        let r = self.rt("ptr", "list_new", &[("i64", "16"), ("i64", "0")]);
                        let y = r.clone();
                        self.range(v, &a, t, |g, i| { let e = g.conv(i, t, &Ty::Any, s); let p = g.rt("ptr", "list_push", &[("ptr", &y), ("i64", "16")]); g.store("%any", &e, &p) });
                        self.any(5, &r)
                    }
                    _ => { self.problem(format!("not implemented yet: {a} as a dynamic value"), s); "undef".into() }
                }
            }
            (Ty::Any, _) => {
                let tag = match &b { Ty::Bool => 1, Ty::Int(..) => 2, Ty::Float(_) => 3, Ty::Text => 4, Ty::List(t) if **t == Ty::Any => 5, Ty::Map(k, x) if **k == Ty::Any && **x == Ty::Any => 6, Ty::Adt(..) if self.kind(&b) == Some(AdtKind::Class) => 8, _ => { self.problem(format!("not implemented yet: a dynamic value as {b}"), s); return "undef".into() } };
                let (p, at) = (self.spill("%any", v), self.at(s));
                let x = self.rt("i64", "any_as", &[("ptr", &p), ("i64", &tag.to_string()), ("ptr", &at)]);
                match &b { Ty::Bool => self.set(&format!("trunc i64 {x} to i1")), Ty::Int(..) => self.cast(&x, &I64, &b, s), Ty::Float(_) => { let f = self.set(&format!("bitcast i64 {x} to double")); self.cast(&f, &Ty::Float(64), &b, s) } _ => self.set(&format!("inttoptr i64 {x} to ptr")) }
            }
            (Ty::Text, Ty::CStr) => self.set(&format!("getelementptr i8, ptr {v}, i64 8")),
            (Ty::CStr, Ty::Text) => self.rt("ptr", "text_from_c", &[("ptr", v)]),
            (Ty::Opt(x), Ty::Opt(y)) => { let c = self.part(&al, v, 0); let u = self.part(&al, v, 1); let u = self.conv(&u, x, y, s); let l = self.lt(y); self.build(&bl, &[("i1".into(), c), (l, u)]) }
            (_, Ty::Adt(..)) if self.kind(&b) == Some(AdtKind::Interface) => {
                if matches!(self.kind(&a), Some(AdtKind::Class | AdtKind::Interface)) { return v.into() }
                // other values are put into an object together with their methods
                let l = format!("{{ ptr, {al} }}");
                let o = self.new_object(&a, &l);
                let p = self.field(&l, &o, 1);
                self.store(&al, v, &p);
                o
            }
            _ if a.is_num() && b.is_num() => self.cast(v, &a, &b, s),
            _ => v.into(),
        }
    }
    /// A conversion that the program asks for.
    fn cast(&mut self, v: &str, from: &Ty, to: &Ty, s: Span) -> V {
        let (a, b) = (self.ct(from), self.ct(to));
        if a == b { return v.into() }
        let (al, bl) = (self.lt(&a), self.lt(&b));
        match (&a, &b) {
            (Ty::Int(x, sg), Ty::Int(y, _)) => if x == y { v.into() } else if x > y { self.set(&format!("trunc {al} {v} to {bl}")) } else { self.set(&format!("{} {al} {v} to {bl}", if *sg { "sext" } else { "zext" })) },
            (Ty::Int(_, sg), Ty::Float(_)) => self.set(&format!("{} {al} {v} to {bl}", if *sg { "sitofp" } else { "uitofp" })),
            (Ty::Float(_), Ty::Int(_, sg)) => { let n = format!("@llvm.fpto{}i.sat.{bl}.f{}", if *sg { 's' } else { 'u' }, if let Ty::Float(b) = a { b } else { 64 }); self.decls.insert(format!("declare {bl} {n}({al})")); self.set(&format!("call {bl} {n}({al} {v})")) }
            (Ty::Float(x), Ty::Float(y)) => self.set(&format!("{} {al} {v} to {bl}", if x > y { "fptrunc" } else { "fpext" })),
            (Ty::Bool, Ty::Int(..)) => self.set(&format!("zext i1 {v} to {bl}")),
            (Ty::Int(..), Ty::Bool) => self.set(&format!("icmp ne {al} {v}, 0")),
            (Ty::Char, Ty::Int(y, _)) | (Ty::Int(y, _), Ty::Char) => if *y == 32 { v.into() } else if (*y > 32) == matches!(a, Ty::Char) { self.set(&format!("zext {al} {v} to {bl}")) } else { self.set(&format!("trunc {al} {v} to {bl}")) },
            (_, Ty::Text) if a != Ty::Any && a != Ty::CStr => { let sb = self.rt("ptr", "sb_new", &[]); self.show(&sb, v, &a, false, s); self.rt("ptr", "sb_done", &[("ptr", &sb)]) }
            (Ty::Any, Ty::Text) => { let (sb, p) = (self.rt("ptr", "sb_new", &[]), self.spill("%any", v)); self.rt("void", "any_show", &[("ptr", &sb), ("ptr", &p), ("i64", "0")]); self.rt("ptr", "sb_done", &[("ptr", &sb)]) }
            (Ty::Adt(..), Ty::Adt(..)) if self.kind(&b) == Some(AdtKind::Class) && !self.cx.is_subtype(&a, &b) => { let c = self.is_type(v, &a, &b, s); let c = self.set(&format!("xor i1 {c}, true")); self.trap_if(&c, &format!("this object is not a {b}"), s); v.into() }
            _ => self.conv(v, &a, &b, s),
        }
    }
    fn is_type(&mut self, v: &str, from: &Ty, want: &Ty, s: Span) -> V {
        let (a, b) = (self.ct(from), self.ct(want));
        if a == Ty::Any {
            let tag = self.part("%any", v, 0);
            let k = match &b { Ty::Bool => 1, Ty::Int(..) => 2, Ty::Float(_) => 3, Ty::Text => 4, Ty::List(_) => 5, Ty::Map(..) => 6, Ty::Fn(..) => 7, _ => 8 };
            let c = self.set(&format!("icmp eq i64 {tag}, {k}"));
            if k != 8 { return c }
            let slot = self.alloca("i1");
            let (y, e) = (self.id("obj"), self.id("end"));
            self.branch(&c, &y, &e);
            self.label(&y);
            let p = self.part("%any", v, 1);
            let p = self.set(&format!("inttoptr i64 {p} to ptr"));
            let r = self.is_type(&p, &b, &b, s);
            self.store("i1", &r, &slot);
            self.label(&e);
            return self.load("i1", &slot);
        }
        if !matches!(self.kind(&b), Some(AdtKind::Class)) { return if a == b { "true".into() } else { self.problem(format!("not implemented yet: testing whether {a} is {b}"), s); "false".into() } }
        let (d, w) = (self.load("ptr", v), self.descriptor(&b));
        let r = self.rt("i64", "is_a", &[("ptr", &d), ("ptr", &w)]);
        self.set(&format!("icmp ne i64 {r}, 0"))
    }
    fn truthy(&mut self, v: &str, t: &Ty, s: Span) -> V {
        let t = self.ct(t);
        let l = self.lt(&t);
        let mode = match self.cx.lang.conf.truth { Truth::C => 1, Truth::Python => 2, Truth::Javascript => 3, _ => 0 };
        match &t {
            Ty::Any => { let (p, a) = (self.spill("%any", v), self.at(s)); let r = self.rt("i64", "any_truthy", &[("ptr", &p), ("i64", &mode.to_string()), ("ptr", &a)]); self.set(&format!("icmp ne i64 {r}, 0")) }
            Ty::Int(..) | Ty::Char => self.set(&format!("icmp ne {l} {v}, 0")),
            Ty::Float(_) => self.set(&format!("fcmp one {l} {v}, 0.0")),
            Ty::Opt(_) => self.part(&l, v, 0),
            Ty::Text if mode > 1 => { let n = self.load("i64", v); self.set(&format!("icmp ne i64 {n}, 0")) }
            Ty::List(_) | Ty::Map(..) if mode == 2 => { let n = self.load("i64", v); self.set(&format!("icmp ne i64 {n}, 0")) }
            Ty::Ptr(_) => self.set(&format!("icmp ne ptr {v}, null")),
            Ty::Bool => v.into(),
            _ => "true".into(),
        }
    }

    // ----- loops over collections -----

    /// Runs `body` for every number of a range.
    fn range(&mut self, v: &str, rt: &Ty, t: &Ty, body: impl FnOnce(&mut Self, &str)) {
        let (rl, l) = (self.lt(rt), self.lt(t));
        let c = if self.signed(t) { 's' } else { 'u' };
        let (a, b, st, inc) = (self.part(&rl, v, 0), self.part(&rl, v, 1), self.part(&rl, v, 2), self.part(&rl, v, 3));
        let i = self.spill(&l, &a);
        let (top, go, end) = (self.id("loop"), self.id("body"), self.id("end"));
        let down = self.set(&format!("icmp slt {l} {st}, 0"));
        self.label(&top);
        let k = self.load(&l, &i);
        let (lt, le, gt, ge) = (self.set(&format!("icmp {c}lt {l} {k}, {b}")), self.set(&format!("icmp {c}le {l} {k}, {b}")), self.set(&format!("icmp {c}gt {l} {k}, {b}")), self.set(&format!("icmp {c}ge {l} {k}, {b}")));
        let (up, dn) = (self.set(&format!("select i1 {inc}, i1 {le}, i1 {lt}")), self.set(&format!("select i1 {inc}, i1 {ge}, i1 {gt}")));
        let ok = self.set(&format!("select i1 {down}, i1 {dn}, i1 {up}"));
        self.branch(&ok, &go, &end);
        self.label(&go);
        body(self, &k);
        // the last number may be the largest one there is
        let last = self.set(&format!("icmp eq {l} {k}, {b}"));
        let n = self.set(&format!("add {l} {k}, {st}"));
        self.store(&l, &n, &i);
        self.branch(&last, &end, &top);
        self.label(&end)
    }
    fn for_each(&mut self, label: &Option<S>, pat: &TPat, source: &Te, body: &Te, otherwise: &Option<B>) {
        let v = self.ex(source);
        let t = self.ct(&source.ty);
        let s = source.span;
        let (cont, end) = (self.id("next"), self.id("done"));
        let lp = LoopG { label: label.clone(), brk: end.clone(), cont: cont.clone(), slot: None, cleanups: self.f.cleanups.len(), is_switch: false };
        let run = |g: &mut Self, x: &str, xt: &Ty| {
            let bad = g.id("nomatch");
            g.pattern(pat, x, xt, &bad);
            g.f.loops.push(lp);
            g.ex(body);
            g.f.loops.pop();
            g.jump(&cont);
            g.label(&bad);
            g.jump(&cont);
            g.label(&cont)
        };
        match &t {
            Ty::Range(e) => self.range(&v, &t, e, |g, i| run(g, i, e)),
            Ty::List(e) => {
                // the list may grow while the loop runs
                let l = self.lt(e);
                let i = self.alloca("i64");
                self.store("i64", "0", &i);
                let (top, go, over) = (self.id("loop"), self.id("body"), self.id("over"));
                self.label(&top);
                let (k, n) = (self.load("i64", &i), self.load("i64", &v));
                let c = self.set(&format!("icmp slt i64 {k}, {n}"));
                self.branch(&c, &go, &over);
                self.label(&go);
                let d = self.data(&v);
                let p = self.set(&format!("getelementptr {l}, ptr {d}, i64 {k}"));
                let x = self.load(&l, &p);
                run(self, &x, e);
                let k = self.set(&format!("add i64 {k}, 1"));
                self.store("i64", &k, &i);
                self.jump(&top);
                self.label(&over)
            }
            Ty::Text | Ty::Map(..) | Ty::Any => {
                let pos = self.alloca("i64");
                self.store("i64", "0", &pos);
                let (top, go, over) = (self.id("loop"), self.id("body"), self.id("over"));
                let av = if t == Ty::Any { self.spill("%any", &v) } else { String::new() };
                self.label(&top);
                let (x, xt) = match &t {
                    Ty::Text => { let (k, n) = (self.load("i64", &pos), self.load("i64", &v)); let c = self.set(&format!("icmp slt i64 {k}, {n}")); self.branch(&c, &go, &over); self.label(&go); (self.rt("ptr", "text_next", &[("ptr", &v), ("ptr", &pos)]), Ty::Text) }
                    Ty::Map(k, _) => { let p = self.rt("ptr", "map_next", &[("ptr", &v), ("ptr", &pos)]); let c = self.set(&format!("icmp ne ptr {p}, null")); self.branch(&c, &go, &over); self.label(&go); let l = self.lt(k); (self.load(&l, &p), (**k).clone()) }
                    _ => { let (o, at) = (self.alloca("%any"), self.at(s)); let r = self.rt("i64", "any_next", &[("ptr", &av), ("ptr", &pos), ("ptr", &o), ("ptr", &at)]); let c = self.set(&format!("icmp ne i64 {r}, 0")); self.branch(&c, &go, &over); self.label(&go); (self.load("%any", &o), Ty::Any) }
                };
                run(self, &x, &xt);
                self.jump(&top);
                self.label(&over)
            }
            Ty::Unit => {}
            t => self.problem(format!("cannot loop over {t}"), s),
        }
        if let Some(o) = otherwise { self.ex(o); }
        self.label(&end)
    }

    // ----- patterns -----

    /// Tests a pattern and declares its names. Jumps to `no` if the value does not fit.
    fn pattern(&mut self, p: &TPat, v: &str, t: &Ty, no: &str) {
        let t = self.ct(t);
        let l = self.lt(&t);
        let test = |g: &mut Self, c: &str| { let ok = g.id("ok"); g.branch(c, &ok, no); g.label(&ok) };
        match p {
            TPat::Any => {}
            TPat::Bind(x, inner) => { if let Some(i) = inner { self.pattern(i, v, &t, no) } self.bind(*x, v) }
            TPat::Value(x) => { let y = self.ex(x); let c = self.equal(v, &y, &t, x.span); test(self, &c) }
            TPat::Range(a, b, inc) => { for (x, op) in [(a, "Ge"), (b, if *inc { "Le" } else { "Lt" })] { if let Some(x) = x { let y = self.ex(x); let (c, _) = self.bin(op, v, &t, &y, &x.ty, x.span); test(self, &c) } } }
            TPat::Tuple(ps) => { let Ty::Tuple(ts) = &t else { return }; for (i, p) in ps.iter().enumerate() { let x = self.part(&l, v, i); self.pattern(p, &x, &ts[i], no) } }
            TPat::Fields(fs) => for (n, p) in fs { let (x, xt) = self.get_field(v, &t, n, Span::default()); self.pattern(p, &x, &xt, no) },
            TPat::Some(p) | TPat::Ok(p) => { let (Ty::Opt(i) | Ty::Res(i, _)) = &t else { return }; let c = self.part(&l, v, 0); test(self, &c); let x = self.part(&l, v, 1); self.pattern(p, &x, i, no) }
            TPat::Err(p) => { let Ty::Res(_, i) = &t else { return }; let c = self.part(&l, v, 0); let c = self.set(&format!("xor i1 {c}, true")); test(self, &c); let x = self.part(&l, v, 2); self.pattern(p, &x, i, no) }
            TPat::Nil => { let c = self.part(&l, v, 0); let c = self.set(&format!("xor i1 {c}, true")); test(self, &c) }
            TPat::Variant(k, ps) => {
                let Ty::Adt(i, _, args) = &t else { return };
                let a = self.cx.ck.adts[*i as usize].clone();
                let g = self.load("i64", v);
                let c = self.set(&format!("icmp eq i64 {g}, {k}"));
                test(self, &c);
                let ts: Vec<Ty> = a.variants[*k as usize].1.iter().map(|f| self.cx.subst(&f.1, &a.params, args)).collect();
                if ps.is_empty() { return }
                let vl = self.variant_type(&ts);
                for (j, p) in ps.iter().enumerate() { if matches!(p, TPat::Any) { continue } let (q, el) = (self.field(&vl, v, j + 1), self.lt(&ts[j])); let x = self.load(&el, &q); self.pattern(p, &x, &ts[j], no) }
            }
            TPat::List(ps, rest) => {
                let Ty::List(e) = &t else { return };
                let n = self.load("i64", v);
                let c = self.set(&format!("icmp {} i64 {n}, {}", if rest.is_some() { "sge" } else { "eq" }, ps.len()));
                test(self, &c);
                let el = self.lt(e);
                let at = rest.as_ref().map_or(ps.len(), |r| r.0);
                for (j, p) in ps.iter().enumerate() {
                    let i = if j < at { j.to_string() } else { self.set(&format!("sub i64 {n}, {}", ps.len() - j)) };
                    let d = self.data(v);
                    let q = self.set(&format!("getelementptr {el}, ptr {d}, i64 {i}"));
                    let x = self.load(&el, &q);
                    self.pattern(p, &x, e, no)
                }
                if let Some((_, Some(r))) = rest { let end = self.set(&format!("sub i64 {n}, {}", ps.len() - at)); let z = self.size(e); let x = self.rt("ptr", "list_slice", &[("ptr", v), ("i64", &at.to_string()), ("i64", &end), ("i64", &z)]); self.bind(*r, &x) }
            }
            TPat::Or(ps) => {
                let yes = self.id("either");
                for (i, p) in ps.iter().enumerate() { let next = if i + 1 == ps.len() { no.to_string() } else { self.id("or") }; self.pattern(p, v, &t, &next); self.jump(&yes); if i + 1 < ps.len() { self.label(&next) } }
                self.label(&yes)
            }
        }
    }

    // ----- exceptions -----

    fn try_of(&mut self, body: &Te, catches: &[TCatch], finally: &Option<B>, otherwise: &Option<B>, ty: &Ty, s: Span) -> V {
        let (slot, l) = self.slot(ty);
        let (caught, end) = (self.id("caught"), self.id("end"));
        // `finally` is clean-up code around everything else
        if let Some(f) = finally { self.f.cleanups.push(Cleanup::Run((**f).clone())) }
        let n = self.f.cleanups.len();
        self.f.handlers.push(Handler { label: caught.clone(), cleanups: n });
        self.into(body, &slot, &l);
        self.f.handlers.pop();
        if let Some(o) = otherwise { self.ex(o); }
        self.jump(&end);
        self.label(&caught);
        for c in catches {
            let next = self.id("catch");
            let v = self.load("%any", "@ling_exc_value");
            if let Some(t) = &c.ty && self.ct(t) != Ty::Any { let k = self.is_type(&v, &Ty::Any, t, s); let ok = self.id("ok"); self.branch(&k, &ok, &next); self.label(&ok) }
            if let Some(x) = c.var { let t = self.cx.ck.vars[x].ty.clone(); if self.ct(&t) != Ty::Unit { let y = self.conv(&v, &Ty::Any, &t, s); self.bind(x, &y) } }
            self.store("i64", "0", "@ling_exc_flag");
            if let Some(g) = &c.guard { let g = self.ex(g); let (ok, no) = (self.id("ok"), self.id("no")); self.branch(&g, &ok, &no); self.label(&no); self.store("i64", "1", "@ling_exc_flag"); self.jump(&next); self.label(&ok) }
            self.into(&c.body, &slot, &l);
            self.jump(&end);
            self.label(&next);
        }
        self.throw_on();
        self.label(&end);
        if finally.is_some() { self.cleanup(n - 1); self.f.cleanups.truncate(n - 1) }
        self.load(&l, &slot)
    }

    // ----- built-in functions -----

    fn builtin(&mut self, n: &str, a: &[Te], res: &Ty, s: Span) -> V {
        let o = self.ex(&a[0]);
        let t = self.ct(&a[0].ty);
        let at = self.at(s);
        match (n, &t) {
            ("length", Ty::Any) => { let p = self.spill("%any", &o); self.rt("i64", "any_len", &[("ptr", &p), ("ptr", &at)]) }
            ("length", Ty::Text) => self.rt("i64", "text_len", &[("ptr", &o)]),
            ("length", _) => self.load("i64", &o),
            ("append", Ty::Any) => { let v = self.ex(&a[1]); let (p, q) = (self.spill("%any", &o), self.spill("%any", &v)); self.rt("void", "any_push", &[("ptr", &p), ("ptr", &q), ("ptr", &at)]) }
            ("append", Ty::List(e)) => { let v = self.ex(&a[1]); let (z, l) = (self.size(e), self.lt(e)); let p = self.rt("ptr", "list_push", &[("ptr", &o), ("i64", &z)]); self.store(&l, &v, &p); "0".into() }
            ("contains", _) => {
                let x = self.ex(&a[1]);
                let r = match &t {
                    Ty::Any => { let (p, q) = (self.spill("%any", &o), self.spill("%any", &x)); self.rt("i64", "any_contains", &[("ptr", &p), ("ptr", &q), ("ptr", &at)]) }
                    Ty::Text => self.rt("i64", "text_contains", &[("ptr", &o), ("ptr", &x)]),
                    Ty::Map(k, _) => { let l = self.lt(k); let p = self.spill(&l, &x); let r = self.rt("ptr", "map_get", &[("ptr", &o), ("ptr", &p)]); return self.set(&format!("icmp ne ptr {r}, null")) }
                    Ty::Range(e) => { let l = self.lt(&t); let (lo, hi, inc) = (self.part(&l, &o, 0), self.part(&l, &o, 1), self.part(&l, &o, 3)); let (c, _) = self.bin("Ge", &x, e, &lo, e, s); let (d, _) = self.bin("Le", &x, e, &hi, e, s); let (f, _) = self.bin("Lt", &x, e, &hi, e, s); let u = self.set(&format!("select i1 {inc}, i1 {d}, i1 {f}")); return self.set(&format!("and i1 {c}, {u}")) }
                    Ty::List(e) => {
                        let slot = self.alloca("i1");
                        let (n, l, found) = (self.load("i64", &o), self.lt(e), self.id("found"));
                        self.store("i1", "false", &slot);
                        let done = self.id("done");
                        self.count(&n, |g, i| { let d = g.data(&o); let p = g.set(&format!("getelementptr {l}, ptr {d}, i64 {i}")); let y = g.load(&l, &p); let c = g.equal(&x, &y, e, s); let no = g.id("no"); g.branch(&c, &found, &no); g.label(&no) });
                        self.jump(&done);
                        self.label(&found);
                        self.store("i1", "true", &slot);
                        self.label(&done);
                        return self.load("i1", &slot);
                    }
                    _ => "0".into(),
                };
                self.set(&format!("icmp ne i64 {r}, 0"))
            }
            ("delete", Ty::Any) => { let k = self.ex(&a[1]); let (p, q) = (self.spill("%any", &o), self.spill("%any", &k)); self.rt("void", "any_delete", &[("ptr", &p), ("ptr", &q), ("ptr", &at)]) }
            ("delete", Ty::Map(k, _)) => { let x = self.ex(&a[1]); let l = self.lt(k); let p = self.spill(&l, &x); self.rt("void", "map_delete", &[("ptr", &o), ("ptr", &p)]) }
            _ => { let _ = res; if t != Ty::Unit { self.problem(format!("not implemented yet: `{n}` for {t}"), s) } "undef".into() }
        }
    }
    /// An array full of zeros. Arrays in arrays are made one by one.
    fn array(&mut self, sizes: &str, t: &Ty) -> V {
        let Ty::List(e) = self.ct(t) else { return "undef".into() };
        let (n, rest) = sizes.split_once(',').unwrap_or((sizes, ""));
        let z = self.size(&e);
        let r = self.rt("ptr", "list_new", &[("i64", &z), ("i64", n)]);
        let a = r.clone();
        let l = self.lt(&e);
        if !rest.is_empty() || matches!(*e, Ty::Text | Ty::List(_)) { self.count(n, |g, i| { let x = if rest.is_empty() { g.zero(&e) } else { g.array(rest, &e) }; let d = g.data(&a); let p = g.set(&format!("getelementptr {l}, ptr {d}, i64 {i}")); g.store(&l, &x, &p) }) }
        r
    }
    fn intrinsic(&mut self, n: &str, a: &[Te], res: &Ty, s: Span) -> V {
        let vals: Vec<(String, V)> = a.iter().map(|x| { let v = self.ex(x); (self.lt(&x.ty), v) }).collect();
        let r = self.lt(res);
        let Some(op) = n.strip_prefix("ling.") else {
            // an LLVM intrinsic; the ending with the type can be left out
            let first = a.first().map(|x| self.ct(&x.ty));
            let last = n.rsplit('.').next().unwrap();
            let typed = last.len() > 1 && last[1..].chars().all(|c| c.is_ascii_digit()) && last.starts_with(['i', 'f']);
            let name = if typed { n.to_string() } else { match first { Some(Ty::Float(b)) => format!("{n}.f{b}"), Some(Ty::Int(b, _)) => format!("{n}.i{b}"), _ => n.to_string() } };
            self.decls.insert(format!("declare {r} @{name}({})", vals.iter().map(|v| v.0.clone()).collect::<Vec<_>>().join(", ")));
            return self.set(&format!("call {r} @{name}({})", vals.iter().map(|v| format!("{} {}", v.0, v.1)).collect::<Vec<_>>().join(", ")));
        };
        if let Some(d) = op.strip_prefix("array:") { return self.array(d, res) }
        if op == "new_memory" && let Ty::Ptr(t) = self.ct(res) { let z = self.size(&t); let n = self.set(&format!("mul i64 {z}, {}", vals[0].1)); return self.rt("ptr", "alloc", &[("i64", &n)]) }
        let elem = a.first().and_then(|x| if let Ty::List(e) = self.ct(&x.ty) { Some((*e).clone()) } else { None });
        match (op, &elem) {
            ("list_reverse", Some(e)) => { let z = self.size(e); self.rt("ptr", "list_reverse", &[("ptr", &vals[0].1), ("i64", &z)]) }
            ("list_sort", Some(e)) => { let (z, k) = (self.size(e), self.key_kind(e, s).to_string()); self.rt("ptr", "list_sort", &[("ptr", &vals[0].1), ("i64", &z), ("i64", &k)]) }
            ("to_text", _) => self.cast(&vals[0].1.clone(), &a[0].ty, &Ty::Text, s),
            ("text_to_int" | "text_to_float", _) => {
                let (l, slot) = if op == "text_to_int" { ("i64", self.alloca("i64")) } else { ("double", self.alloca("double")) };
                let ok = self.rt("i64", op, &[("ptr", &vals[0].1), ("ptr", &slot)]);
                let ok = self.set(&format!("icmp ne i64 {ok}, 0"));
                let v = self.load(l, &slot);
                self.build(&r, &[("i1".into(), ok), (l.into(), v)])
            }
            ("text_starts" | "text_ends", _) => { let v = self.rt("i64", op, &[("ptr", &vals[0].1), ("ptr", &vals[1].1)]); self.set(&format!("icmp ne i64 {v}, 0")) }
            ("text_upper" | "text_lower" | "text_trim" | "text_split" | "text_join" | "text_replace" | "text_repeat", _) => { let v: Vec<(&str, &str)> = vals.iter().map(|v| (&*v.0, &*v.1)).collect(); self.rt("ptr", op, &v) }
            _ => { self.problem(format!("there is no `{n}`"), s); "undef".into() }
        }
    }
}

fn has_lambda(t: &Te) -> bool { match &t.k { K::Lambda(_) => true, K::Conv(x) => has_lambda(x), _ => false } }
