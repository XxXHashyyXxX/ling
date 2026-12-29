//! Values of helper code, and the nodes of programs.
use crate::definition::ast::{Ex, HPat};
use crate::diag::{Span, S};
use crate::typing::types::Ty;
use std::cell::Cell;
use std::rc::Rc;

pub type N = Rc<Node>;

/// A piece of a program: a syntax node made by the parser, or a Core node.
#[derive(Debug)]
pub struct Node {
    /// `Stmt.Let` for syntax nodes, `Let` for Core nodes.
    pub kind: S,
    pub core: bool,
    pub parts: Vec<(S, Val)>,
    pub span: Span,
    pub id: u32,
    /// Rule, and case or operator, that made a syntax node.
    pub from: (u32, From),
    pub syntax: Option<N>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum From { None, Case(u32), Op(u32, u32), Hole }

#[derive(Clone, Debug)]
pub struct Name { pub text: S, pub span: Span, pub mark: u32, pub id: u32 }

#[derive(Clone, Debug, Default)]
pub enum Val {
    #[default]
    None,
    Unit,
    Bool(bool), Int(i128), Float(f64), Text(S),
    Name(Name),
    Node(N), Type(Ty), Span(Span),
    List(Rc<Vec<Val>>), Tuple(Rc<Vec<Val>>), Set(Rc<Vec<Val>>),
    Map(Rc<Vec<(Val, Val)>>),
    Data { ty: S, variant: S, fields: Rc<Vec<(S, Val)>> },
    /// The name of a kind of node, a type or an enum variant without fields.
    Kind(S),
    Fn(Rc<Closure>),
    Analysis(Rc<crate::optimize::flow::Result>),
}

pub struct Closure { pub params: Vec<HPat>, pub body: Ex, pub env: crate::meaning::interp::Env, pub named: Option<S> }
impl std::fmt::Debug for Closure { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "function") } }

thread_local! { static IDS: Cell<u32> = const { Cell::new(1) }; }
pub fn fresh_id() -> u32 { IDS.with(|i| { i.set(i.get() + 1); i.get() }) }

impl Name {
    pub fn new(text: &str, span: Span) -> Name { Name { text: text.into(), span, mark: 0, id: fresh_id() } }
}

impl Node {
    pub fn core(kind: &str, parts: Vec<(S, Val)>, span: Span) -> N {
        Rc::new(Node { kind: kind.into(), core: true, parts, span, id: fresh_id(), from: (0, From::None), syntax: None })
    }
    pub fn get(&self, part: &str) -> &Val {
        self.parts.iter().find(|p| &*p.0 == part).map_or(&Val::None, |p| &p.1)
    }
    pub fn with(&self, f: impl FnOnce(&mut Vec<(S, Val)>)) -> N {
        let mut parts = self.parts.clone();
        f(&mut parts);
        Rc::new(Node { kind: self.kind.clone(), core: self.core, parts, span: self.span, id: fresh_id(), from: self.from, syntax: self.syntax.clone() })
    }
}

impl Val {
    pub fn list(v: Vec<Val>) -> Val { Val::List(Rc::new(v)) }
    pub fn text(s: &str) -> Val { Val::Text(s.into()) }
    pub fn is_none(&self) -> bool { matches!(self, Val::None) }
    pub fn node(&self) -> Option<&N> { if let Val::Node(n) = self { Some(n) } else { None } }
    pub fn items(&self) -> &[Val] {
        match self { Val::List(v) | Val::Tuple(v) | Val::Set(v) => v, _ => &[] }
    }
    pub fn as_text(&self) -> Option<S> {
        match self { Val::Text(s) | Val::Kind(s) => Some(s.clone()), Val::Name(n) => Some(n.text.clone()), _ => None }
    }
    pub fn truthy(&self) -> bool { matches!(self, Val::Bool(true)) }
    pub fn span(&self) -> Option<Span> {
        match self {
            Val::Node(n) => Some(n.span),
            Val::Name(n) => Some(n.span),
            Val::Span(s) => Some(*s),
            Val::List(v) | Val::Tuple(v) => { let a = v.first()?.span()?; Some(v.last().and_then(|l| l.span()).map_or(a, |b| a.to(b))) }
            _ => None,
        }
    }
    pub fn describe(&self) -> &'static str {
        match self {
            Val::None => "none", Val::Unit => "nothing", Val::Bool(_) => "true or false", Val::Int(_) => "a whole number", Val::Float(_) => "a number",
            Val::Text(_) => "text", Val::Name(_) => "a name", Val::Node(_) => "a node", Val::Type(_) => "a type", Val::Span(_) => "a position",
            Val::List(_) => "a list", Val::Tuple(_) => "a pair", Val::Set(_) => "a set", Val::Map(_) => "a map", Val::Data { .. } => "a record",
            Val::Kind(_) => "a kind", Val::Fn(_) => "a function", Val::Analysis(_) => "the result of an analysis",
        }
    }
    /// Structural equality. Positions and node numbers do not count.
    pub fn same(&self, o: &Val) -> bool {
        match (self, o) {
            (Val::None, Val::None) | (Val::Unit, Val::Unit) => true,
            (Val::Bool(a), Val::Bool(b)) => a == b,
            (Val::Int(a), Val::Int(b)) => a == b,
            (Val::Float(a), Val::Float(b)) => a == b,
            (Val::Int(a), Val::Float(b)) | (Val::Float(b), Val::Int(a)) => *a as f64 == *b,
            (Val::Name(a), Val::Name(b)) => a.text == b.text && a.mark == b.mark,
            (Val::Node(a), Val::Node(b)) => Rc::ptr_eq(a, b) || (a.kind == b.kind && a.core == b.core && {
                let f = |n: &N| n.parts.iter().filter(|p| !p.1.is_none()).cloned().collect::<Vec<_>>();
                let (x, y) = (f(a), f(b));
                x.len() == y.len() && x.iter().zip(&y).all(|(p, q)| p.0 == q.0 && p.1.same(&q.1))
            }),
            (Val::Type(a), Val::Type(b)) => a == b,
            (Val::Span(a), Val::Span(b)) => a == b,
            (Val::List(a), Val::List(b)) | (Val::Tuple(a), Val::Tuple(b)) => a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.same(y)),
            (Val::Set(a), Val::Set(b)) => a.len() == b.len() && a.iter().all(|x| b.iter().any(|y| x.same(y))),
            (Val::Map(a), Val::Map(b)) => a.len() == b.len() && a.iter().all(|x| b.iter().any(|y| x.0.same(&y.0) && x.1.same(&y.1))),
            (Val::Data { ty: a, variant: b, fields: c }, Val::Data { ty: x, variant: y, fields: z }) => a == x && b == y && c.len() == z.len() && c.iter().zip(z.iter()).all(|(p, q)| p.1.same(&q.1)),
            _ => match (self.as_text(), o.as_text()) { (Some(a), Some(b)) => a == b, _ => false },
        }
    }
}

/// A node as text, in the form that `ling show core` prints.
pub fn show_val(v: &Val, out: &mut String, depth: usize) {
    match v {
        Val::None => *out += "none",
        Val::Unit => *out += "()",
        Val::Bool(b) => *out += &b.to_string(),
        Val::Int(i) => *out += &i.to_string(),
        Val::Float(f) => *out += &format!("{f:?}"),
        Val::Text(s) => *out += &crate::diag::quote(s),
        Val::Name(n) => *out += &n.text,
        Val::Kind(k) => *out += k,
        Val::Type(t) => *out += &t.to_string(),
        Val::Node(n) => show_node(n, out, depth),
        Val::List(v) | Val::Tuple(v) | Val::Set(v) => {
            let long = v.iter().any(|x| matches!(x, Val::Node(n) if matches!(&*n.kind, "Let" | "Function" | "Assign" | "While" | "If" | "Print" | "Return" | "ForEach" | "Block" | "Seq")));
            out.push('[');
            for (i, x) in v.iter().enumerate() {
                if long { *out += "\n"; *out += &"  ".repeat(depth + 1) } else if i > 0 { *out += " " }
                show_val(x, out, depth + 1);
                if i + 1 < v.len() || long { out.push(',') }
            }
            if long && !v.is_empty() { *out += "\n"; *out += &"  ".repeat(depth) }
            out.push(']')
        }
        o => *out += o.describe(),
    }
}
pub fn show_node(n: &Node, out: &mut String, depth: usize) {
    *out += &n.kind;
    out.push('(');
    let sig = crate::meaning::core::signature(&n.kind);
    let mut first = true;
    let mut gap = false;
    for (i, (k, v)) in n.parts.iter().enumerate() {
        if v.is_none() { gap = true; continue }
        if !first { *out += ", " }
        first = false;
        if gap || sig.is_none_or(|s| s.parts.get(i).is_none_or(|p| p.name != &**k || p.optional)) { *out += k; *out += ": " }
        show_val(v, out, depth);
    }
    out.push(')')
}
