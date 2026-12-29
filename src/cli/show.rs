//! `ling show`: a program at each stage.
use crate::diag::*;
use crate::driver::{Language, Options};
use crate::typing::typed::*;
use crate::typing::types::Ty;
use crate::meaning::value::*;

fn leaf(v: &Val) -> Option<String> {
    match v { Val::Node(n) => match n.parts.as_slice() { [] => Some(n.kind.to_string()), [(_, v)] if !matches!(v, Val::Node(_) | Val::List(_)) => leaf(v).map(|s| format!("{} {s}", n.kind)), _ => None }, Val::List(l) if l.is_empty() => Some("(none)".into()), Val::List(_) => None, Val::None => Some("(missing)".into()), Val::Name(n) => Some(n.text.to_string()), v => { let mut s = String::new(); show_val(v, &mut s, 0); Some(s) } }
}
pub fn tree(n: &N) -> String {
    fn wide(n: &N) -> usize { n.parts.iter().map(|p| p.0.chars().count()).max().unwrap_or(0) }
    fn go(v: &Val, name: &str, pre: &str, last: bool, out: &mut String) {
        *out += &format!("{pre}{} {name}", if last { "└─" } else { "├─" });
        let next = format!("{pre}{}", if last { "   " } else { "│  " });
        if let Some(l) = leaf(v) { *out += &l; out.push('\n'); return }
        match v { Val::Node(n) => { *out += &n.kind; out.push('\n'); parts(n, &next, out) } v => { out.push('\n'); for (i, x) in v.items().iter().enumerate() { go(x, "", &next, i + 1 == v.items().len(), out) } } }
    }
    fn parts(n: &N, pre: &str, out: &mut String) {
        // a rule that is only a list shows its items directly
        if let [(_, v @ Val::List(l))] = n.parts.as_slice() && n.from.0 == 0 { for (i, x) in l.iter().enumerate() { go(x, "", pre, i + 1 == v.items().len(), out) } return }
        for (i, (k, v)) in n.parts.iter().enumerate() { go(v, &format!("{:<1$} ", format!("{k}:"), if n.parts.iter().any(|p| leaf(&p.1).is_some()) { wide(n) + 1 } else { 0 }), pre, i + 1 == n.parts.len(), out) }
    }
    let mut out = format!("{}\n", n.kind);
    parts(n, "", &mut out);
    out
}
/// The type of every expression, or where every name is declared.
pub fn typed(l: &Language, t: &N, path: &str, names: bool, o: &Options) -> Result<String, Vec<Diag>> {
    let (cx, p) = l.check(t, path, 0, o);
    let bad: Vec<Diag> = cx.diags.iter().filter(|d| d.level == Level::Error).cloned().collect();
    if !bad.is_empty() { return Err(bad) }
    let mut all: Vec<(Span, String)> = vec![];
    fn walk(t: &Te, f: &mut dyn FnMut(&Te)) { f(t); t.each(&mut |x| walk(x, f)) }
    let mut roots = vec![&p.main];
    roots.extend(cx.ck.funcs.iter().filter_map(|f| f.body.as_ref()));
    roots.extend(cx.ck.lams.iter().map(|l| &l.body));
    let home = t.span.file;
    let mut see = |t: &Te| {
        if t.span.file != home || t.span.end == t.span.start { return }
        if names {
            let to = match &t.k { K::Var(v) => { let v = &cx.ck.vars[*v]; (v.span, format!("{} `{}`", if v.global { "variable" } else { "local variable or parameter" }, v.name)) } K::Fn(f, _) => { let f = &cx.ck.funcs[*f]; (f.node.span, format!("function `{}`", f.name)) } _ => return };
            let place = if to.0.file == 0 { "in the library".into() } else { let (l, c) = line_col(to.0); format!("declared at {}:{l}:{c}", file(to.0.file).name) };
            all.push((t.span, format!("{}, {place}", to.1)));
        } else {
            if matches!(t.ty, Ty::Unit | Ty::Never) || matches!(t.k, K::Block(_) | K::Conv(_)) { return }
            all.push((t.span, cx.zonk(&t.ty).to_string()));
        }
    };
    for r in roots { walk(r, &mut see) }
    all.sort_by_key(|a| (a.0.start, a.0.end));
    all.dedup();
    let mut head = String::new();
    if !names { for f in cx.ck.funcs.iter().filter(|f| f.node.span.file == home && f.owner.is_none()) { let t = crate::typing::typed::fn_ty(f.ptys.iter().map(|t| cx.zonk(t)).collect(), cx.zonk(&f.ret)); head += &format!("{}: {t}\n", f.name) } }
    Ok(head + &all.into_iter().map(|(s, m)| { let (l, c) = line_col(s); let t = text_of(s).split_whitespace().collect::<Vec<_>>().join(" "); let t = if t.chars().count() > 40 { t.chars().take(39).collect::<String>() + "…" } else { t }; format!("{:<8} {t:<40} {m}\n", format!("{l}:{c}")) }).collect::<String>())
}
