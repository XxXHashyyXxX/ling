//! Types of the programs being compiled.
use crate::definition::ast::TyEx;
use crate::diag::S;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    /// Not known yet.
    Var(u32),
    /// A type parameter. The part after `#` keeps parameters of different functions apart.
    Param(S),
    Int(u16, bool), Float(u16), Bool, Char, Text, CStr, Unit, Never, Any,
    /// Follows from an earlier mistake; fits everything.
    Error,
    List(Rc<Ty>), Map(Rc<Ty>, Rc<Ty>), Opt(Rc<Ty>), Res(Rc<Ty>, Rc<Ty>), Ptr(Rc<Ty>), Range(Rc<Ty>),
    Tuple(Rc<Vec<Ty>>),
    Fn(Rc<Vec<Ty>>, Rc<Ty>),
    /// A struct, enum, class or interface of the program.
    Adt(u32, S, Rc<Vec<Ty>>),
}

pub const I64: Ty = Ty::Int(64, true);

thread_local! { static NAMES: RefCell<Vec<(Ty, S)>> = const { RefCell::new(vec![]) }; }
/// The names that the language gives to machine types, for messages.
pub fn set_names(v: Vec<(Ty, S)>) { NAMES.with(|n| *n.borrow_mut() = v) }

impl Ty {
    pub fn map(&self, f: &mut dyn FnMut(&Ty) -> Option<Ty>) -> Ty {
        if let Some(t) = f(self) { return t }
        let mut r = |t: &Rc<Ty>| Rc::new(t.map(f));
        match self {
            Ty::List(a) => Ty::List(r(a)), Ty::Opt(a) => Ty::Opt(r(a)), Ty::Ptr(a) => Ty::Ptr(r(a)), Ty::Range(a) => Ty::Range(r(a)),
            Ty::Map(a, b) => { let a = r(a); Ty::Map(a, r(b)) }
            Ty::Res(a, b) => { let a = r(a); Ty::Res(a, r(b)) }
            Ty::Tuple(v) => Ty::Tuple(Rc::new(v.iter().map(|t| t.map(f)).collect())),
            Ty::Fn(v, b) => { let v = v.iter().map(|t| t.map(f)).collect(); Ty::Fn(Rc::new(v), Rc::new(b.map(f))) }
            Ty::Adt(i, n, v) => Ty::Adt(*i, n.clone(), Rc::new(v.iter().map(|t| t.map(f)).collect())),
            t => t.clone(),
        }
    }
    pub fn any(&self, f: &mut dyn FnMut(&Ty) -> bool) -> bool {
        let mut y = false;
        self.map(&mut |t| { y |= f(t); None });
        y
    }
    pub fn is_int(&self) -> bool { matches!(self, Ty::Int(..)) }
    pub fn is_float(&self) -> bool { matches!(self, Ty::Float(_)) }
    pub fn is_num(&self) -> bool { self.is_int() || self.is_float() }
}

/// A machine type by name, without arguments.
pub fn machine(n: &str) -> Option<Ty> {
    Some(match n {
        "bool" => Ty::Bool, "char" => Ty::Char, "text" => Ty::Text, "unit" => Ty::Unit, "never" => Ty::Never, "any" => Ty::Any, "cstring" => Ty::CStr,
        "isize" | "c_long" | "c_longlong" => I64, "usize" | "c_size" | "c_ulong" => Ty::Int(64, false), "c_int" => Ty::Int(32, true), "c_uint" => Ty::Int(32, false), "c_char" => Ty::Int(8, true), "c_short" => Ty::Int(16, true),
        "f16" => Ty::Float(16), "f32" => Ty::Float(32), "f64" => Ty::Float(64),
        _ => { let (s, d) = (n.starts_with('i'), n.get(1..)?); if !(s || n.starts_with('u')) { return None } match d.parse::<u16>() { Ok(b) if (1..=128).contains(&b) => Ty::Int(b, s), _ => return None } }
    })
}
/// Names of machine types that this version does not have yet.
pub fn planned(n: &str) -> bool { matches!(n, "bigint" | "decimal" | "bytes" | "set" | "array" | "slice" | "simd" | "task" | "channel" | "weak" | "f128") }

pub fn applied(n: &str, a: &[Ty]) -> Option<Ty> {
    let r = |i: usize| Rc::new(a[i].clone());
    Some(match (n, a.len()) {
        ("list", 1) => Ty::List(r(0)), ("range", 1) => Ty::Range(r(0)), ("option", 1) => Ty::Opt(r(0)), ("ptr", 1) => Ty::Ptr(r(0)), ("map", 2) => Ty::Map(r(0), r(1)), ("result", 2) => Ty::Res(r(0), r(1)),
        ("()", 0) => Ty::Unit, ("()", _) => Ty::Tuple(Rc::new(a.to_vec())),
        ("fn", n) => Ty::Fn(Rc::new(a[..n - 1].to_vec()), r(n - 1)),
        _ => return None,
    })
}
/// A helper-code type as a machine type, if it is one; `names` gives other names a meaning.
pub fn from_ex(t: &TyEx, names: &mut dyn FnMut(&TyEx) -> Option<Ty>) -> Result<Ty, (String, crate::diag::Span)> {
    if t.args.is_empty() && let Some(m) = machine(&t.name) { return Ok(m) }
    if let Some(t) = names(t) { return Ok(t) }
    if planned(&t.name) { return Err((format!("not implemented yet: the type `{}`", t.name), t.span)) }
    let a: Vec<Ty> = t.args.iter().map(|a| from_ex(a, names)).collect::<Result<_, _>>()?;
    applied(&t.name, &a).ok_or_else(|| (format!("there is no type `{}`", t.name), t.span))
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(n) = NAMES.with(|n| n.borrow().iter().find(|x| x.0 == *self).map(|x| x.1.clone())) { return f.write_str(&n) }
        let list = |v: &[Ty]| v.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(", ");
        match self {
            Ty::Var(_) => f.write_str("_"),
            Ty::Param(n) => f.write_str(n.split('#').next().unwrap()),
            Ty::Int(b, s) => write!(f, "{}{b}", if *s { 'i' } else { 'u' }),
            Ty::Float(b) => write!(f, "f{b}"),
            Ty::Bool => f.write_str("bool"), Ty::Char => f.write_str("char"), Ty::Text => f.write_str("text"), Ty::CStr => f.write_str("cstring"),
            Ty::Unit => f.write_str("nothing"), Ty::Never => f.write_str("never"), Ty::Any => f.write_str("any"), Ty::Error => f.write_str("unknown"),
            Ty::List(a) => write!(f, "[{a}]"), Ty::Opt(a) => write!(f, "{a}?"), Ty::Ptr(a) => write!(f, "ptr<{a}>"), Ty::Range(a) => write!(f, "range of {a}"),
            Ty::Map(a, b) => write!(f, "map<{a}, {b}>"),
            Ty::Res(a, b) => write!(f, "Result<{a}, {b}>"),
            Ty::Tuple(v) => write!(f, "({})", list(v)),
            Ty::Fn(a, b) => write!(f, "({}) -> {b}", list(a)),
            Ty::Adt(_, n, a) => if a.is_empty() { f.write_str(n) } else { write!(f, "{n}<{}>", list(a)) },
        }
    }
}
