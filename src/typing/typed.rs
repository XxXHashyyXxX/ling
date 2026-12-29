//! The checked program: every expression with its type.
use crate::diag::{Span, S};
use crate::typing::types::Ty;
use std::rc::Rc;

pub type VarId = usize;
pub type FnId = usize;
pub type B = Box<Te>;

#[derive(Clone, Debug)]
pub struct Te { pub ty: Ty, pub k: K, pub span: Span }

#[derive(Clone, Debug)]
pub enum K {
    Int(i128), Float(f64), Bool(bool), Text(S), Char(char), Unit, Nil,
    Var(VarId), Fn(FnId, Vec<Ty>),
    Let(VarId, Option<B>), LetPat(TPat, B), Assign(B, B), Update { target: B, op: S, value: B, old: bool },
    Block(Vec<Te>), If(B, B, Option<B>),
    Loop { label: Option<S>, cond: Option<B>, body: B, step: Option<B>, otherwise: Option<B>, post: bool },
    ForEach { label: Option<S>, pat: TPat, source: B, body: B, otherwise: Option<B> },
    Break(Option<S>, Option<B>), Continue(Option<S>), Return(Option<B>), Defer(B),
    Bin(S, B, B), Un(S, B), And(B, B), Or(B, B), Truthy(B),
    Call(B, Vec<Te>), Method { obj: B, name: S, args: Vec<Te>, parent: bool }, Rt(S, Vec<Te>),
    /// Items, and whether each one is a list to be spread out.
    List(Vec<(bool, Te)>), Map(Vec<(Te, Te)>), Tuple(Vec<Te>), Range(B, B, bool, Option<B>),
    Field(B, S), Index(B, B), Slice(B, Option<B>, Option<B>, Option<B>),
    Record(Vec<(S, Te)>, Option<B>), Variant(u32, Vec<Te>), New(Vec<Te>), Object(Vec<(Te, Te)>),
    Some(B), Ok(B), Err(B), IsNil(B), Unwrap(B, Option<S>), Coalesce(B, B), SafeField(B, S), Propagate(B),
    Match(B, Vec<TArm>), Switch { value: B, cases: Vec<(Vec<Te>, Te)>, default: Option<usize>, fall: bool },
    Lambda(usize), Conv(B), Cast(B), IsType(B, Ty, Option<VarId>), IsVariant(B, S),
    Print(B, bool), ReadLine, Interp(Vec<Te>), Throw(Option<B>), Panic(B), Assert(B, Option<B>),
    Try { body: B, catches: Vec<TCatch>, finally: Option<B>, otherwise: Option<B> },
    /// The address of a variable, field or item.
    Addr(B),
    Llvm(S, Vec<Te>), Intrinsic(S, Vec<Te>), Unreachable, Likely(B, bool), SizeOf(Ty),
    Error,
}

impl Te {
    /// Calls `f` with every direct part.
    pub fn each<'a>(&'a self, f: &mut dyn FnMut(&'a Te)) {
        fn o<'a>(x: &'a Option<B>, f: &mut dyn FnMut(&'a Te)) { if let Some(x) = x { f(x) } }
        match &self.k {
            K::Let(_, x) | K::Return(x) | K::Break(_, x) | K::Throw(x) => o(x, f),
            K::LetPat(_, x) | K::Defer(x) | K::Un(_, x) | K::Truthy(x) | K::Field(x, _) | K::Some(x) | K::Ok(x) | K::Err(x) | K::IsNil(x) | K::Unwrap(x, _) | K::SafeField(x, _) | K::Propagate(x) | K::Conv(x) | K::Cast(x) | K::IsType(x, ..) | K::IsVariant(x, _) | K::Print(x, _) | K::Panic(x) | K::Likely(x, _) | K::Addr(x) => f(x),
            K::Assign(a, b) | K::Update { target: a, value: b, .. } | K::Bin(_, a, b) | K::And(a, b) | K::Or(a, b) | K::Index(a, b) | K::Coalesce(a, b) => { f(a); f(b) }
            K::Block(v) | K::Rt(_, v) | K::Tuple(v) | K::Variant(_, v) | K::New(v) | K::Interp(v) | K::Llvm(_, v) | K::Intrinsic(_, v) => v.iter().for_each(f),
            K::If(a, b, c) => { f(a); f(b); o(c, f) }
            K::Loop { cond, body, step, otherwise, .. } => { o(cond, f); f(body); o(step, f); o(otherwise, f) }
            K::ForEach { source, body, otherwise, .. } => { f(source); f(body); o(otherwise, f) }
            K::Call(c, v) => { f(c); v.iter().for_each(f) }
            K::Method { obj, args, .. } => { f(obj); args.iter().for_each(f) }
            K::List(v) => v.iter().for_each(|x| f(&x.1)),
            K::Map(v) | K::Object(v) => v.iter().for_each(|x| { f(&x.0); f(&x.1) }),
            K::Range(a, b, _, c) => { f(a); f(b); o(c, f) }
            K::Slice(a, b, c, d) => { f(a); o(b, f); o(c, f); o(d, f) }
            K::Record(v, b) => { v.iter().for_each(|x| f(&x.1)); o(b, f) }
            K::Match(v, a) => { f(v); for a in a { if let Some(g) = &a.guard { f(g) } f(&a.body) } }
            K::Switch { value, cases, .. } => { f(value); for c in cases { c.0.iter().for_each(&mut *f); f(&c.1) } }
            K::Assert(a, b) => { f(a); o(b, f) }
            K::Try { body, catches, finally, otherwise } => { f(body); for c in catches { if let Some(g) = &c.guard { f(g) } f(&c.body) } o(finally, f); o(otherwise, f) }
            K::Int(_) | K::Float(_) | K::Bool(_) | K::Text(_) | K::Char(_) | K::Unit | K::Nil | K::Var(_) | K::Fn(..) | K::Continue(_) | K::Lambda(_) | K::ReadLine | K::Unreachable | K::SizeOf(_) | K::Error => {}
        }
    }
}

#[derive(Clone, Debug)]
pub struct TArm { pub pat: TPat, pub guard: Option<Te>, pub body: Te }
#[derive(Clone, Debug)]
pub struct TCatch { pub var: Option<VarId>, pub ty: Option<Ty>, pub guard: Option<Te>, pub body: Te }

#[derive(Clone, Debug)]
pub enum TPat {
    Any, Bind(VarId, Option<Box<TPat>>), Value(B), Range(Option<B>, Option<B>, bool),
    Tuple(Vec<TPat>), List(Vec<TPat>, Option<(usize, Option<VarId>)>),
    Variant(u32, Vec<TPat>), Some(Box<TPat>), Nil, Ok(Box<TPat>), Err(Box<TPat>),
    Fields(Vec<(S, TPat)>), Or(Vec<TPat>),
}

#[derive(Clone, Debug)]
pub struct Var { pub name: S, pub ty: Ty, pub mutable: bool, pub global: bool, pub assigned: bool, pub captured: bool, pub owner: usize, pub span: Span, pub used: bool, pub maybe_empty: bool }

#[derive(Clone, Debug)]
pub struct Lam { pub params: Vec<VarId>, pub body: Te, pub captures: Vec<VarId>, pub ret: Ty }

/// Something about types that can only be decided later.
#[derive(Clone, Debug)]
pub enum Cons {
    Bin { op: S, l: Ty, r: Ty, res: Ty, spans: (Span, Span), span: Span },
    Un { op: S, v: Ty, res: Ty, span: Span },
    Member { obj: Ty, name: S, args: Option<Vec<Ty>>, res: Ty, span: Span },
    Index { obj: Ty, index: Ty, res: Ty, span: Span },
    Iter { src: Ty, item: Ty, span: Span },
    Call { f: Ty, args: Vec<Ty>, res: Ty, span: Span },
}

#[derive(Clone, Debug, Default)]
pub struct Scheme { pub params: Vec<S>, pub cons: Vec<Cons> }

#[derive(Clone, Debug, PartialEq)]
pub enum Stage { Todo, Doing, Done }

#[derive(Clone, Debug)]
pub struct FnInfo {
    pub name: S,
    pub node: crate::meaning::value::N,
    pub params: Vec<VarId>,
    pub ptys: Vec<Ty>,
    pub defaults: Vec<Option<crate::meaning::value::N>>,
    pub ret: Ty,
    pub scheme: Scheme,
    pub stage: Stage,
    pub body: Option<Te>,
    pub library: bool,
    pub external: Option<(S, Option<S>, bool)>,
    pub owner: Option<(u32, bool)>,
    pub module: usize,
    pub linkage_c: bool,
    pub is_abstract: bool,
}

/// A part of an enum variant: its name, if it has one, and its type.
pub type VariantField = (Option<S>, Ty);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AdtKind { Struct, Enum, Class, Interface }

#[derive(Clone, Debug)]
pub struct Adt {
    pub name: S, pub kind: AdtKind, pub params: Vec<S>, pub span: Span,
    pub fields: Vec<(S, Ty, Option<crate::meaning::value::N>)>,
    pub variants: Vec<(S, Vec<VariantField>)>,
    pub parent: Option<Ty>,
    pub interfaces: Vec<Ty>,
    pub methods: Vec<(S, FnId)>,
    pub ctor: Option<FnId>,
    pub is_abstract: bool, pub is_final: bool,
}

pub struct Program { pub main: Te, pub entry: Option<FnId> }

pub fn te(k: K, ty: Ty, span: Span) -> Te { Te { ty, k, span } }
pub fn bx(t: Te) -> B { Box::new(t) }
pub fn fn_ty(a: Vec<Ty>, r: Ty) -> Ty { Ty::Fn(Rc::new(a), Rc::new(r)) }
