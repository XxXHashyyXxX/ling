//! The settings blocks of a definition, checked and in one place.
use crate::definition::ast::*;
use crate::diag::*;
use crate::syntax::grammar::{choice, setting, word_of, words};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Inferred, Static, Gradual, Dynamic }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Errors { Traps, Results, Exceptions }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Overflow { Trap, Wrap, Undefined, Saturate }
#[derive(Clone, PartialEq, Debug)]
pub enum Truth { Strict, C, Python, Javascript, Func(S) }

#[derive(Clone, Debug)]
pub struct Conf {
    pub mode: Mode, pub errors: Errors, pub overflow: Overflow, pub overflow_unsigned: Overflow, pub truth: Truth,
    pub floor: bool, pub bounds: bool, pub entry: Option<S>, pub zero_init: bool, pub tail_calls: bool,
    pub everywhere: bool, pub declare_by_assign: bool, pub function_scope: bool, pub shadow: S, pub redeclare: bool, pub unused: S,
    pub by_count: bool,
    /// Core operator → method name.
    pub operators: HashMap<S, Vec<S>>,
    pub search: Vec<S>, pub extensions: Vec<S>, pub exports_all: bool, pub cycles: bool, pub path_separator: S,
    pub checks: HashMap<S, S>, pub link: Vec<S>,
}

const KNOWN: &[(&str, &str, &[&str])] = &[
    // block, setting, values that work; an empty list means that any value is fine
    ("layout", "style", &["free", "lines", "semicolons", "indent", "offside"]), ("layout", "ignore_inside", &[]), ("layout", "never_split", &[]), ("layout", "continue_with", &[]), ("layout", "continue_before", &[]), ("layout", "opens_after", &[]), ("layout", "top_level", &["true"]), ("layout", "tabs", &["error"]),
    ("types", "mode", &["inferred", "static", "gradual", "dynamic"]), ("types", "generics", &["specialize"]), ("types", "subtyping", &["nominal"]), ("types", "empty", &["tracked"]), ("types", "operators", &[]), ("types", "narrowing", &["true"]), ("types", "polymorphic_values", &["true"]),
    ("names", "variables", &["after", "anywhere"]), ("names", "functions", &["anywhere"]), ("names", "scope", &["block", "function"]), ("names", "assignment", &["update", "declare"]), ("names", "shadowing", &["allow", "warn", "forbid"]), ("names", "redeclare", &["forbid", "allow"]), ("names", "unknown", &["error"]), ("names", "namespaces", &["shared", "split"]), ("names", "overloads", &["forbid", "by_count"]), ("names", "unused", &["off", "warn", "error"]), ("names", "case", &["sensitive"]), ("names", "ignore_unused", &["_"]),
    ("behavior", "memory", &["gc"]), ("behavior", "errors", &["traps", "results", "exceptions"]), ("behavior", "evaluation", &["strict"]), ("behavior", "argument_order", &["left_to_right", "any"]), ("behavior", "overflow", &["trap", "wrap", "undefined", "saturate"]), ("behavior", "division", &["truncate", "floor"]), ("behavior", "divide_by_zero", &["trap"]), ("behavior", "float_math", &["exact"]), ("behavior", "bounds", &["checked", "unchecked"]), ("behavior", "truthiness", &[]), ("behavior", "equality", &["value"]), ("behavior", "strings", &["utf8"]), ("behavior", "uninitialized", &["forbid", "zero"]), ("behavior", "tail_calls", &["allow", "always"]), ("behavior", "concurrency", &["none"]), ("behavior", "objects", &["fixed"]), ("behavior", "entry", &[]), ("behavior", "eval", &["off"]),
    ("modules", "style", &["files"]), ("modules", "search", &[]), ("modules", "extensions", &[]), ("modules", "exports", &["marked", "all"]), ("modules", "cycles", &["allow", "forbid"]), ("modules", "path_separator", &[]),
    ("target", "output", &["executable"]), ("target", "link", &[]), ("target", "triple", &["host"]),
    ("diagnostics", "max_errors", &[]), ("diagnostics", "warnings", &["on"]), ("diagnostics", "color", &["auto"]),
    ("checks", "missing_return", &["error", "warn", "off"]), ("checks", "match_exhaustive", &["error", "warn", "off"]), ("checks", "unreachable_code", &["error", "warn", "off"]), ("checks", "uninitialized", &["error"]),
];

pub fn read(def: &Def, notes: &mut Vec<Diag>) -> Res<Conf> {
    for (block, settings) in &def.settings {
        for s in settings {
            if let Some(arg) = &s.arg && !(block == "behavior" && &*s.name == "overflow" && &**arg == "unsigned") { notes.push(Diag::warning(format!("not implemented yet: `{}({})`; this setting is ignored", s.name, arg), s.span)); continue }
            let Some(k) = KNOWN.iter().find(|k| k.0 == block && k.1 == &*s.name) else {
                let all: Vec<&str> = KNOWN.iter().filter(|k| k.0 == block).map(|k| k.1).collect();
                let mut d = Diag::warning(format!("the setting `{}` is not known in `{block}`, or not implemented yet; it is ignored", s.name), s.span);
                if let Some(x) = similar(&s.name, all.into_iter()).first() { d = d.help(format!("did you mean `{x}`?")) }
                notes.push(d);
                continue;
            };
            if k.2.is_empty() { continue }
            for v in &s.values {
                if matches!(&*v.k, ExK::If(..)) { continue }
                let w = word_of(v).unwrap_or("".into());
                if !k.2.contains(&&*w) { return Err(Box::new(Diag::error(format!("`{}: {}` is not implemented", s.name, text_of(v.span)), v.span).help(format!("this version of Ling can use {}", k.2.iter().map(|x| format!("`{x}`")).collect::<Vec<_>>().join(", "))))) }
            }
            for x in &s.sub { notes.push(Diag::warning(format!("not implemented yet: `{}` inside `{}`; it is ignored", x.name, s.name), x.span)) }
        }
    }
    let on = |b: &str, n: &str, d: &str, w: &str| &*choice(def, b, n, d) == w;
    // a value such as `if release { wrap } else { trap }` is decided when the compiler runs
    let pick = |s: Option<&Setting>, d: &str| -> S {
        let Some(e) = s.and_then(|s| s.values.first()) else { return d.into() };
        if let ExK::If(c, a, b) = &*e.k {
            let yes = match &*c.k { ExK::Var(n) => OPTIONS.with(|o| o.borrow().get(n).copied()).unwrap_or(false), _ => false };
            let inner = |e: &Ex| match &*e.k { ExK::Block(v) => v.last().and_then(word_of), _ => word_of(e) };
            return (if yes { inner(a) } else { b.as_ref().and_then(inner) }).unwrap_or(d.into());
        }
        word_of(e).unwrap_or(d.into())
    };
    let over = |w: &str| match w { "wrap" => Overflow::Wrap, "undefined" => Overflow::Undefined, "saturate" => Overflow::Saturate, _ => Overflow::Trap };
    let overflow = over(&pick(setting(def, "behavior", "overflow"), "trap"));
    let unsigned = def.settings.get("behavior").and_then(|v| v.iter().rev().find(|s| &*s.name == "overflow" && s.arg.is_some())).map_or(overflow, |s| over(&pick(Some(s), "trap")));
    let mut operators = HashMap::new();
    if let Some(s) = setting(def, "types", "operators") {
        for o in &s.sub {
            let mut v = vec![];
            fn get(e: &Ex, v: &mut Vec<S>) { match &*e.k { ExK::Bin("or", a, b) => { get(a, v); get(b, v) } ExK::Field(_, f, _) => v.push(f.clone()), ExK::Bin(..) => {} _ => v.extend(word_of(e)) } }
            for e in &o.values { get(e, &mut v) }
            if v.is_empty() { return err("the value is the name of a method, such as `\"plus\"`", o.span) }
            operators.insert(o.name.clone(), v);
        }
    }
    let ext = words(setting(def, "modules", "extensions"));
    let header = |n: &str| def.header.iter().find(|s| &*s.name == n).map(|s| words(Some(s))).unwrap_or_default();
    let mut extensions: Vec<S> = ext;
    extensions.extend(header("files").iter().map(|f| f.trim_start_matches('*').into()));
    if extensions.is_empty() { extensions.push(format!(".{}", def.name.to_lowercase()).as_str().into()) }
    let entry = pick(setting(def, "behavior", "entry"), "top_level");
    let mode = match &*choice(def, "types", "mode", "inferred") { "static" => Mode::Static, "gradual" => Mode::Gradual, "dynamic" => Mode::Dynamic, _ => Mode::Inferred };
    Ok(Conf {
        mode, errors: match &*choice(def, "behavior", "errors", "traps") { "results" => Errors::Results, "exceptions" => Errors::Exceptions, _ => Errors::Traps },
        overflow, overflow_unsigned: unsigned,
        truth: match &*choice(def, "behavior", "truthiness", "strict") { "strict" => Truth::Strict, "c" => Truth::C, "python" => Truth::Python, "javascript" => Truth::Javascript, f => { if !def.funcs.iter().any(|x| &*x.name == f) { return err(format!("`{f}` is neither a kind of truthiness nor a function"), setting(def, "behavior", "truthiness").unwrap().span) } Truth::Func(f.into()) } },
        floor: on("behavior", "division", "truncate", "floor"), bounds: !on("behavior", "bounds", "checked", "unchecked"), entry: (&*entry != "top_level").then_some(entry), zero_init: on("behavior", "uninitialized", "forbid", "zero"), tail_calls: on("behavior", "tail_calls", "allow", "always"),
        everywhere: on("names", "variables", "after", "anywhere"), declare_by_assign: on("names", "assignment", "update", "declare"), function_scope: on("names", "scope", "block", "function"), shadow: choice(def, "names", "shadowing", "allow"), redeclare: on("names", "redeclare", "forbid", "allow"), unused: choice(def, "names", "unused", "off"),
        by_count: on("names", "overloads", "forbid", "by_count"),
        operators, search: { let v = words(setting(def, "modules", "search")); if v.is_empty() { vec![".".into()] } else { v } }, extensions, exports_all: !on("modules", "exports", "marked", "marked"), cycles: !on("modules", "cycles", "allow", "forbid"), path_separator: choice(def, "modules", "path_separator", "/"),
        checks: def.settings.get("checks").map(|v| v.iter().filter_map(|s| Some((s.name.clone(), s.values.first().and_then(word_of)?))).collect()).unwrap_or_default(),
        link: words(setting(def, "target", "link")),
    })
}

thread_local! { pub static OPTIONS: std::cell::RefCell<HashMap<S, bool>> = std::cell::RefCell::new(HashMap::new()); }
