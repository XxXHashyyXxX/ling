//! Analyses: facts that depend on the order in which code runs.
//!
//! The walk follows the structure of the program. Where paths meet, `join` combines their
//! states; loops are repeated until nothing changes.
use crate::definition::ast::Analysis;
use crate::diag::*;
use crate::meaning::interp::{Cx, R, Stop, env, fail};
use crate::meaning::value::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Default)]
pub struct Result { before: RefCell<HashMap<u32, Val>>, after: RefCell<HashMap<u32, Val>>, pub at_end: Val, start: Val }
impl Result {
    pub fn before(&self, n: &N) -> Val { self.before.borrow().get(&n.id).cloned().unwrap_or(self.start.clone()) }
    pub fn after(&self, n: &N) -> Val { self.after.borrow().get(&n.id).cloned().unwrap_or(self.start.clone()) }
}

/// What a node does to the state, and how two states are combined.
enum How<'a> { User(&'a Analysis), Live, Assigned }

/// A state, or nothing if this place cannot be reached.
type St = Option<Val>;
#[derive(Default)]
struct Exits { returns: St, breaks: Vec<St>, continues: Vec<St> }

struct Walk<'a> { how: How<'a>, forward: bool, out: Result, exits: Exits }

const ORDER: &[&str] = &["callee", "object", "source", "left", "right", "index", "key", "value", "args", "items", "fields", "entries", "parts", "result", "cond", "message"];

impl<'l> Cx<'l> {
    pub fn run_analysis(&mut self, a: &Rc<Analysis>, f: &Val, span: Span) -> R<Val> {
        let v = env(None);
        v.put(&a.param, f.clone());
        let start = self.eval(&a.start, &v)?;
        self.analyse(How::User(a), a.forward, start, f, span)
    }
    pub fn builtin_analysis(&mut self, n: &str, f: &Val, span: Span) -> R<Val> {
        let mut start = vec![];
        if n == "assigned" && let Val::Node(f) = f {
            let f = self.meaning(f)?;
            for p in f.get("params").items() { if let Val::Node(p) = p { start.push(self.meaning(p)?.get("name").clone()) } }
        }
        let (how, forward) = if n == "assigned" { (How::Assigned, true) } else { (How::Live, false) };
        self.analyse(how, forward, Val::Set(Rc::new(start)), f, span)
    }
    fn analyse(&mut self, how: How, forward: bool, start: Val, f: &Val, span: Span) -> R<Val> {
        let Val::Node(f) = self.deep(f)? else { return fail("an analysis needs a function", span) };
        let body = match f.get("body") { Val::Node(b) => b.clone(), _ => f.clone() };
        let mut w = Walk { how, forward, out: Result { start: start.clone(), ..Result::default() }, exits: Exits { returns: if forward { None } else { Some(start.clone()) }, ..Exits::default() } };
        let end = w.node(self, &body, Some(start.clone()))?;
        let end = if forward { w.join(self, end, w.exits.returns.clone())? } else { end };
        w.out.at_end = end.unwrap_or(start);
        Ok(Val::Analysis(Rc::new(w.out)))
    }
}

impl Walk<'_> {
    fn join(&self, cx: &mut Cx, a: St, b: St) -> R<St> {
        let (Some(a), Some(b)) = (&a, &b) else { return Ok(a.or(b)) };
        let set = |v: Vec<Val>| Ok(Some(Val::Set(Rc::new(v))));
        let has = |s: &Val, x: &Val| s.items().iter().any(|y| y.same(x));
        match self.how {
            How::User(u) => { let f = cx.eval(&u.join, &env(None))?; cx.call(&f, vec![a.clone(), b.clone()], u.join.span).map(Some) }
            How::Live => set(a.items().iter().cloned().chain(b.items().iter().filter(|x| !has(a, x)).cloned()).collect()),
            How::Assigned => set(a.items().iter().filter(|x| has(b, x)).cloned().collect()),
        }
    }
    /// The effect of one node, without its parts.
    fn effect(&self, cx: &mut Cx, n: &N, s: Val) -> R<Val> {
        let target = || match n.get("target") { Val::Node(t) if &*t.kind == "Var" => Some(t.get("name").clone()), _ => None };
        let add = |s: &Val, x: Val| if s.items().iter().any(|y| y.same(&x)) { s.clone() } else { Val::Set(Rc::new(s.items().iter().cloned().chain([x]).collect())) };
        let remove = |s: &Val, x: &Val| Val::Set(Rc::new(s.items().iter().filter(|y| !y.same(x)).cloned().collect()));
        Ok(match (&self.how, &*n.kind) {
            (How::User(u), _) => {
                for (p, e) in &u.at {
                    let v = env(None);
                    v.put("state", s.clone());
                    if cx.matches(p, &Val::Node(n.clone()), &v)? { return match cx.eval(e, &v) { Ok(x) | Err(Stop::Return(x)) => Ok(x), Err(e) => Err(e) } }
                }
                s
            }
            (How::Live, "Var") => add(&s, n.get("name").clone()),
            (How::Live, "Assign") => match target() { Some(x) => remove(&s, &x), None => s },
            (How::Live, "Let") => remove(&s, n.get("name")),
            (How::Assigned, "Assign") => match target() { Some(x) => add(&s, x), None => s },
            (How::Assigned, "Let") if !n.get("value").is_none() => add(&s, n.get("name").clone()),
            _ => s,
        })
    }
    fn part(&mut self, cx: &mut Cx, n: &N, p: &str, s: St) -> R<St> { match n.get(p) { Val::Node(x) => { let x = x.clone(); self.node(cx, &x, s) } Val::List(l) => self.list(cx, l, s), _ => Ok(s) } }
    fn list(&mut self, cx: &mut Cx, l: &[Val], mut s: St) -> R<St> {
        let nodes: Vec<&N> = l.iter().filter_map(|x| x.node()).collect();
        if self.forward { for n in nodes { s = self.node(cx, n, s)? } } else { for n in nodes.into_iter().rev() { s = self.node(cx, n, s)? } }
        Ok(s)
    }
    fn plain(&mut self, cx: &mut Cx, n: &N, mut s: St) -> R<St> {
        let mut parts: Vec<S> = n.parts.iter().filter(|p| matches!(p.1, Val::Node(_) | Val::List(_))).map(|p| p.0.clone()).collect();
        parts.sort_by_key(|p| ORDER.iter().position(|o| **o == **p).unwrap_or(ORDER.len()));
        // the variable on the left of an assignment is not read
        if matches!(&*n.kind, "Assign") && n.get("target").node().is_some_and(|t| &*t.kind == "Var") { parts.retain(|p| &**p != "target") }
        if !self.forward { parts.reverse() }
        for p in parts { s = self.part(cx, n, &p, s)? }
        Ok(s)
    }
    fn node(&mut self, cx: &mut Cx, n: &N, s: St) -> R<St> {
        let fw = self.forward;
        if !fw && let Some(s) = &s { self.out.after.borrow_mut().insert(n.id, s.clone()); }
        let r = match &*n.kind {
            "Lambda" | "Function" => return Ok(s), // runs at another time
            "If" if fw => { let c = self.part(cx, n, "cond", s)?; let a = self.part(cx, n, "then", c.clone())?; let b = self.part(cx, n, "otherwise", c)?; self.join(cx, a, b)? }
            "If" => { let a = self.part(cx, n, "then", s.clone())?; let b = self.part(cx, n, "otherwise", s)?; let c = self.join(cx, a, b)?; self.part(cx, n, "cond", c)? }
            "And" | "Or" | "Coalesce" => { let (a, b) = if &*n.kind == "Coalesce" { ("value", "fallback") } else { ("left", "right") }; if fw { let l = self.part(cx, n, a, s)?; let r = self.part(cx, n, b, l.clone())?; self.join(cx, l, r)? } else { let r = self.part(cx, n, b, s.clone())?; let m = self.join(cx, s, r)?; self.part(cx, n, a, m)? } }
            "Match" | "Switch" => {
                let v = if fw { self.part(cx, n, "value", s.clone())? } else { s.clone() };
                let mut out: St = if &*n.kind == "Switch" || n.get("arms").items().is_empty() { v.clone() } else { None };
                self.exits.breaks.push(None);
                for a in n.get("arms").items().iter().chain(n.get("cases").items()) { if let Val::Node(a) = a { let g = if fw { self.part(cx, a, "guard", v.clone())? } else { v.clone() }; let b = self.part(cx, a, "body", g)?; out = self.join(cx, out, b)? } }
                let b = self.exits.breaks.pop().unwrap();
                let out = self.join(cx, out, b)?;
                if fw { out } else { self.part(cx, n, "value", out)? }
            }
            "While" | "DoWhile" | "Loop" | "ForEach" => {
                let mut s = if fw { self.part(cx, n, "source", s)? } else { s };
                let end = s.clone();
                let mut result = s.clone();
                for _ in 0..50 {
                    self.exits.breaks.push(if fw { None } else { end.clone() });
                    self.exits.continues.push(if fw { None } else { s.clone() });
                    let next = if fw {
                        let c = if &*n.kind == "DoWhile" { s.clone() } else { self.part(cx, n, "cond", s.clone())? };
                        let b = self.part(cx, n, "body", c.clone())?;
                        let k = self.exits.continues.last().cloned().unwrap();
                        let b = self.join(cx, b, k)?;
                        let b = self.part(cx, n, "step", b)?;
                        result = match &*n.kind { "DoWhile" => self.part(cx, n, "cond", b.clone())?, "Loop" => None, _ => c };
                        b
                    } else {
                        let b = self.part(cx, n, "step", s.clone())?;
                        let b = self.part(cx, n, "body", b)?;
                        let c = self.join(cx, b, end.clone())?;
                        let c = self.part(cx, n, "cond", c)?;
                        result = c.clone();
                        c
                    };
                    self.exits.continues.pop();
                    let b = self.exits.breaks.pop().unwrap();
                    if fw { result = self.join(cx, result, b)? }
                    let m = self.join(cx, s.clone(), next)?;
                    let done = match (&m, &s) { (Some(a), Some(b)) => a.same(b), (None, None) => true, _ => false };
                    s = m;
                    if done { break }
                }
                let r = self.part(cx, n, "otherwise", result)?;
                if fw { r } else { self.part(cx, n, "source", r)? }
            }
            "Return" | "Throw" | "Panic" => { if fw { let s = self.part(cx, n, "value", s)?; let r = self.exits.returns.take(); self.exits.returns = self.join(cx, r, s)?; None } else { let e = self.exits.returns.clone(); self.part(cx, n, "value", e)? } }
            "Break" | "Continue" => {
                let brk = &*n.kind == "Break";
                let old = if brk { self.exits.breaks.pop() } else { self.exits.continues.pop() };
                let Some(old) = old else { return Ok(None) };
                let (new, r) = if fw { (self.join(cx, old, s)?, None) } else { (old.clone(), old) };
                if brk { self.exits.breaks.push(new) } else { self.exits.continues.push(new) }
                r
            }
            _ => {
                if fw {
                    let s = self.plain(cx, n, s)?;
                    let Some(s) = s else { return Ok(None) };
                    self.out.before.borrow_mut().insert(n.id, s.clone());
                    let r = self.effect(cx, n, s)?;
                    self.out.after.borrow_mut().insert(n.id, r.clone());
                    // the variable that is assigned to counts as reached when it has its new value
                    if &*n.kind == "Assign" && let Val::Node(t) = n.get("target") && &*t.kind == "Var" { self.out.before.borrow_mut().insert(t.id, r.clone()); self.out.after.borrow_mut().insert(t.id, r.clone()); }
                    return Ok(Some(r));
                }
                let Some(s) = s else { return Ok(None) };
                let r = self.effect(cx, n, s)?;
                let r = self.plain(cx, n, Some(r))?;
                if let Some(r) = &r { self.out.before.borrow_mut().insert(n.id, r.clone()); }
                return Ok(r);
            }
        };
        // nodes with a flow of their own can still have an effect
        let r = match r { Some(s) => Some(self.effect(cx, n, s)?), None => None };
        if fw { if let Some(s) = &r { self.out.after.borrow_mut().insert(n.id, s.clone()); } } else if let Some(s) = &r { self.out.before.borrow_mut().insert(n.id, s.clone()); }
        Ok(r)
    }
}

impl<'l> Cx<'l> {
    /// Whether running a piece of a program can change the value of an expression.
    pub fn changes(&mut self, body: &Val, x: &N) -> R<bool> {
        let name = match &*x.kind { "Var" => x.get("name").as_text(), _ => None };
        fn names(v: &Val, out: &mut Vec<S>) { match v { Val::Node(n) => { if &*n.kind == "Var" { out.extend(n.get("name").as_text()) } n.parts.iter().for_each(|p| names(&p.1, out)) } Val::List(l) => l.iter().for_each(|x| names(x, out)), _ => {} } }
        let mut used = vec![];
        match name { Some(n) => used.push(n), None => names(&Val::Node(x.clone()), &mut used) }
        self.changes_any(body, &used)
    }
    fn changes_any(&mut self, v: &Val, used: &[S]) -> R<bool> {
        Ok(match v {
            Val::Node(n) => {
                let mentions = |v: &Val| { fn f(v: &Val, u: &[S]) -> bool { match v { Val::Node(n) => &*n.kind == "Var" && n.get("name").as_text().is_some_and(|t| u.contains(&t)) || n.parts.iter().any(|p| f(&p.1, u)), Val::List(l) => l.iter().any(|x| f(x, u)), _ => false } } f(v, used) };
                match &*n.kind {
                    "Assign" | "Update" if mentions(n.get("target")) => return Ok(true),
                    "Append" | "Delete" if mentions(n.get("object")) || mentions(n.get("target")) => return Ok(true),
                    // a function that is not pure may change what it is given
                    "Call" if mentions(n.get("args")) && !self.is_pure(n)? => return Ok(true),
                    _ => {}
                }
                for (_, p) in &n.parts { if self.changes_any(p, used)? { return Ok(true) } }
                false
            }
            Val::List(l) => { for x in l.iter() { if self.changes_any(x, used)? { return Ok(true) } } false }
            _ => false,
        })
    }
}
