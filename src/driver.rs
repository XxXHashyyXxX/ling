//! Puts the parts together: from a `.ling` file to a language, and from a program to LLVM IR.
use crate::definition::ast::*;
use crate::typing::check::*;
use crate::diag::*;
use crate::codegen::ir;
use crate::meaning::interp::{Cx, Lang, Stop};
use crate::syntax::parse::Parser;
use crate::typing::types;
use crate::meaning::value::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The parts of the library that a language can include.
static STD: &[(&str, &str)] = &[
    ("std.runtime.collections", include_str!("../library/std/runtime/collections.ling")),
    ("std.runtime.text", include_str!("../library/std/runtime/text.ling")),
    ("std.runtime.math", include_str!("../library/std/runtime/math.ling")),
];

/// Files that were packed into a compiler, or files on disk.
pub type Load = Rc<dyn Fn(&Path) -> Option<String>>;
pub fn from_disk() -> Load { Rc::new(|p| std::fs::read_to_string(p).ok()) }

/// Files that have been read already.
type Trees = Rc<RefCell<HashMap<String, (N, Vec<Diag>)>>>;

pub struct Language { pub lang: &'static Lang, pub load: Load, pub notes: Vec<Diag>, trees: Trees }

/// Settings of one run of the compiler.
#[derive(Clone)]
pub struct Options { pub level: u32, pub allow: Vec<String>, pub deny: Vec<String> }
impl Default for Options { fn default() -> Options { Options { level: 2, allow: vec![], deny: vec![] } } }

pub struct Compiled { pub ir: String, pub libs: Vec<S>, pub warnings: Vec<Diag>, pub trace: Vec<(Span, S, usize, String, String)> }

/// Reads a language definition and prepares it for use.
pub fn language(path: &Path, load: Load, options: &[(String, String)]) -> Result<Language, Vec<Diag>> {
    let mut notes = vec![];
    let one = |d: Box<Diag>| vec![*d];
    let mut def = crate::definition::reader::read(path, &*load, &mut notes).map_err(one)?;
    include_std(&mut def).map_err(one)?;
    let mut opts: HashMap<S, Val> = HashMap::new();
    for (n, ty, v, _) in &def.options {
        let given = options.iter().find(|o| *o.0 == **n).map(|o| o.1.clone());
        let v = match (&*v.k, given) {
            (_, Some(g)) => match &*ty.name { "bool" => Val::Bool(g != "false"), "int" => Val::Int(g.parse().unwrap_or(0)), "list" => Val::list(g.split(',').map(Val::text).collect()), _ => Val::text(&g) },
            (ExK::Bool(b), _) => Val::Bool(*b),
            (ExK::Int(i), _) => Val::Int(*i),
            (ExK::Str(p), _) => Val::text(&p.iter().map(|p| if let Piece::Text(t) = p { t.to_string() } else { String::new() }).collect::<String>()),
            _ => Val::list(vec![]),
        };
        crate::definition::conf::OPTIONS.with(|o| o.borrow_mut().insert(n.clone(), v.truthy()));
        opts.insert(n.clone(), v);
    }
    // the library files belong to the language and are packed with it
    for l in &def.library {
        if let Lib::Prelude(p, s) | Lib::Module(_, p, s) = l {
            let Some(t) = load(Path::new(&**p)) else { return Err(vec![Diag::error(format!("cannot read `{p}`"), *s)]) };
            if !def.files.iter().any(|f| *f.0 == **p) { def.files.push((p.to_string(), t)) }
        }
    }
    let g = crate::syntax::grammar::build(&def).map_err(one)?;
    let conf = crate::definition::conf::read(&def, &mut notes).map_err(one)?;
    let names: Vec<(types::Ty, S)> = if def.user_types.is_empty() { [("Int", "i64"), ("Float", "f64"), ("Bool", "bool"), ("Text", "text")].iter().map(|(a, b)| (types::machine(b).unwrap(), S::from(*a))).collect() } else {
        let mut v = vec![];
        for (n, ps, t, _) in &def.user_types { if ps.is_empty() { match types::from_ex(t, &mut |_| None) { Ok(t) => v.push((t, n.clone())), Err((m, s)) => return Err(vec![Diag::error(m, s)]) } } }
        v
    };
    types::set_names(names);
    let funcs = def.funcs.iter().map(|f| (f.name.clone(), Rc::new(f.clone()))).collect();
    let constructs = def.constructs.iter().map(|f| (f.name.clone(), Rc::new(f.clone()))).collect();
    let analyses = def.analyses.iter().map(|f| (f.name.clone(), Rc::new(f.clone()))).collect();
    let lang = Box::leak(Box::new(Lang { def, g, funcs, constructs, analyses, quotes: RefCell::new(HashMap::new()), options: opts, conf }));
    Ok(Language { lang, load, notes, trees: Rc::new(RefCell::new(HashMap::new())) })
}

/// Replaces `include std.runtime.…` by the declarations behind it.
fn include_std(def: &mut Def) -> Res<()> {
    let wanted: Vec<(S, Span)> = def.library.iter().filter_map(|l| if let Lib::Include(n, s) = l { Some((n.clone(), *s)) } else { None }).collect();
    def.library.retain(|l| !matches!(l, Lib::Include(..)));
    for (n, s) in wanted {
        let Some((_, text)) = STD.iter().find(|p| p.0 == &*n) else {
            let known: Vec<&str> = STD.iter().map(|p| p.0).collect();
            return Err(Box::new(Diag::error(format!("not implemented yet: `include {n}`"), s).help(format!("this version has {}", known.join(", ")))));
        };
        let part = crate::definition::reader::read(Path::new(&format!("<{n}>")), &|_| Some(text.to_string()), &mut vec![])?;
        let own: Vec<S> = def.library.iter().filter_map(|l| match l { Lib::Func { name, .. } | Lib::Extern { name, .. } => Some(name.clone()), _ => None }).collect();
        // what the language defines itself comes first
        def.library.extend(part.library.into_iter().filter(|l| !matches!(l, Lib::Func { name, .. } | Lib::Extern { name, .. } if own.contains(name))));
        def.funcs.extend(part.funcs);
    }
    Ok(())
}

impl Language {
    /// Reads a program with the grammar of the language.
    pub fn parse(&self, path: &str, text: &str) -> (Option<N>, Vec<Diag>) {
        let text = text.replace("\r\n", "\n");
        let id = add_file(path, &text);
        self.parse_file(id, &text)
    }
    fn parse_file(&self, id: u32, text: &str) -> (Option<N>, Vec<Diag>) {
        let stops: Vec<S> = self.lang.def.recover.iter().flat_map(|r| r.1.clone()).collect();
        let p = Parser::new(&self.lang.g, self.lang, text, id, &stops).program();
        let mut d = p.errors;
        d.extend(p.warnings);
        (p.tree, d)
    }
    /// The library as Core nodes, ready to be declared.
    fn library(&self, cx: &mut Cx<'static>) -> Vec<N> {
        let mut out = vec![];
        for l in &self.lang.def.library {
            let (name, params, result, span) = match l { Lib::Func { name, params, result, span, .. } => (name, params, result, *span), Lib::Extern { name, params, result, span, .. } => (name, params, result, *span), _ => continue };
            let mut generics: Vec<S> = vec![];
            let mut ty = |t: &TyEx, cx: &mut Cx<'static>| -> Val {
                match cx.library_type(t, &mut generics) { Ok(t) => Val::Type(t), Err(Stop::Fail(d)) => { cx.report(*d); Val::Type(types::Ty::Error) } Err(_) => Val::None }
            };
            let mut ps = vec![];
            for (n, t) in params { let t = ty(t, cx); let nm = Name::new(n, span); ps.push((nm.clone(), Node::core("Param", vec![("name".into(), Val::Name(nm)), ("type".into(), t)], span))) }
            let r = match result { Some(t) => ty(t, cx), None => Val::Type(types::Ty::Unit) };
            let fname = Val::Name(Name::new(name, span));
            let list = Val::list(ps.iter().map(|p| Val::Node(p.1.clone())).collect());
            if let Lib::Extern { symbol, library, variadic, .. } = l {
                out.push(Node::core("Extern", vec![("name".into(), fname), ("symbol".into(), Val::text(symbol)), ("params".into(), list), ("result".into(), r), ("library".into(), library.as_ref().map_or(Val::None, |l| Val::text(l))), ("variadic".into(), Val::Bool(*variadic))], span));
                continue;
            }
            let Lib::Func { body, .. } = l else { unreachable!() };
            // the body is written once, with uses of the parameters in place of values
            let v = crate::meaning::interp::env(None);
            for (n, p) in &ps { let u = Node::core("Var", vec![("name".into(), Val::Name(Name { id: fresh_id(), ..n.clone() }))], span); if let Val::Type(t) = p.get("type") { cx.ck.node_ty.insert(u.id, t.clone()); } v.put(n_text(n), Val::Node(u)) }
            cx.at.push((span, None));
            let b = cx.run(body, &v).map_err(Stop::Fail).and_then(|b| cx.node_of(b, span));
            cx.at.pop();
            let b = match b { Ok(b) => b, Err(Stop::Fail(d)) => { cx.report(*d); continue } Err(_) => continue };
            let gs = Val::list(generics.iter().map(|g| Val::Node(Node::core("TypeParam", vec![("name".into(), Val::Name(Name::new(g, span)))], span))).collect());
            out.push(Node::core("Function", vec![("name".into(), fname), ("params".into(), list), ("body".into(), Val::Node(b)), ("result".into(), r), ("type_params".into(), gs)], span));
        }
        out
    }
    fn loader(&self) -> Loader {
        let (load, lang, trees, me) = (self.load.clone(), self.lang, self.trees.clone(), Language { lang: self.lang, load: self.load.clone(), notes: vec![], trees: self.trees.clone() });
        Rc::new(move |path, from| {
            let conf = &lang.conf;
            // a module of the library, then files near the program
            let mut paths: Vec<PathBuf> = lang.def.library.iter().filter_map(|l| if let Lib::Module(n, p, _) = l && **n == *path { Some(PathBuf::from(&**p)) } else { None }).collect();
            let dir = Path::new(from).parent().unwrap_or(Path::new(""));
            for s in &conf.search { for e in std::iter::once("").chain(conf.extensions.iter().map(|e| &**e)) { paths.push(dir.join(&**s).join(format!("{path}{e}"))) } }
            for p in paths {
                let Some(text) = load(&p) else { continue };
                let shown = p.components().filter(|c| !matches!(c, std::path::Component::CurDir)).collect::<PathBuf>().to_string_lossy().into_owned();
                if let Some((t, _)) = trees.borrow().get(&shown) { return Some((shown.as_str().into(), Some(t.clone()), vec![])) }
                let (t, d) = me.parse(&shown, &text);
                if let Some(t) = &t { trees.borrow_mut().insert(shown.clone(), (t.clone(), vec![])); }
                return Some((shown.as_str().into(), t, d));
            }
            None
        })
    }
    /// Checks a parsed program. The result can be used to generate code.
    pub fn check(&self, tree: &N, path: &str, optimize: u32, o: &Options) -> (Cx<'static>, crate::typing::typed::Program) {
        let mut cx = Cx::new(self.lang);
        cx.ck.loader = Some(self.loader());
        cx.ck.optimize = optimize;
        let mut preludes = vec![];
        for l in &self.lang.def.library { if let Lib::Prelude(p, s) = l { let Some(t) = (self.load)(Path::new(&**p)) else { cx.report(Diag::error(format!("cannot read `{p}`"), *s)); continue }; let cached = self.trees.borrow().get(&**p).cloned(); let t = match cached { Some(t) => Some(t.0), None => { let (t, d) = self.parse(p, &t); for d in d { cx.report(d) } if let Some(t) = &t { self.trees.borrow_mut().insert(p.to_string(), (t.clone(), vec![])); } t } }; if let Some(t) = t { preludes.push((t, p.clone())) } } }
        let libs = self.library(&mut cx);
        let p = cx.program(tree, path, &libs, &preludes);
        if optimize == 0 && !cx.diags.iter().any(|d| d.level == Level::Error) { cx.run_checks(tree, &o.allow) }
        (cx, p)
    }
    fn sort(&self, mut d: Vec<Diag>, o: &Options) -> (Vec<Diag>, Vec<Diag>) {
        for x in &mut d { if x.level == Level::Warning && x.code.as_ref().is_some_and(|c| o.deny.contains(c)) { x.level = Level::Error } }
        d.retain(|x| x.level == Level::Error || !x.code.as_ref().is_some_and(|c| o.allow.contains(c)));
        d.sort_by_key(|x| (x.span.file, x.span.start));
        d.into_iter().partition(|x| x.level == Level::Error)
    }
    /// The Core tree after the optimizations of the language.
    pub fn core(&self, tree: &N, path: &str, o: &Options, optimize: bool) -> Result<(N, Cx<'static>), Vec<Diag>> {
        let (mut cx, _) = self.check(tree, path, 0, o);
        let (errors, _) = self.sort(std::mem::take(&mut cx.diags), o);
        if !errors.is_empty() { return Err(errors) }
        let one = |s: Stop, cx: &Cx| vec![*cx.stop_diag(s, tree.span)];
        let n = if optimize && o.level > 0 { cx.ck.optimize = o.level; match cx.optimize_node(tree) { Ok(n) => n, Err(s) => return Err(one(s, &cx)) } } else { match cx.deep(&Val::Node(tree.clone())) { Ok(Val::Node(n)) => n, Ok(_) => unreachable!(), Err(s) => return Err(one(s, &cx)) } };
        Ok((n, cx))
    }
    pub fn compile(&self, path: &str, text: &str, o: &Options) -> Result<Compiled, Vec<Diag>> {
        let (tree, d) = self.parse(path, text);
        self.compile_tree(tree, path, d, o)
    }
    pub fn compile_tree(&self, tree: Option<N>, path: &str, mut d: Vec<Diag>, o: &Options) -> Result<Compiled, Vec<Diag>> {
        let Some(tree) = tree else { return Err(d) };
        let (mut cx, mut p) = self.check(&tree, path, 0, o);
        d.append(&mut cx.diags);
        let (errors, warnings) = self.sort(d, o);
        if !errors.is_empty() { return Err(errors.into_iter().chain(warnings).collect()) }
        let rules = !self.lang.def.optimizes.is_empty() || !self.lang.def.passes.is_empty();
        let mut trace = vec![];
        if rules && o.level > 0 {
            cx.ck.optimize = o.level;
            let better = cx.optimize_node(&tree).map_err(|s| vec![*cx.stop_diag(s, tree.span)])?;
            trace = std::mem::take(&mut cx.ck.trace);
            (cx, p) = self.check(&better, path, o.level, o);
            trace.append(&mut cx.ck.trace);
            let (errors, _) = self.sort(std::mem::take(&mut cx.diags), o);
            if let Some(e) = errors.first() {
                let mut e = e.clone().help("the program is correct; an `optimize` rule or a pass of the language has produced code that is not");
                e.helps.reverse();
                return Err(vec![e]);
            }
        }
        let g = ir::generate(&mut cx, &p)?;
        let mut libs = g.libs;
        for l in &self.lang.conf.link { if !libs.contains(l) { libs.push(l.clone()) } }
        Ok(Compiled { ir: g.ir, libs, warnings, trace })
    }
}
fn n_text(n: &Name) -> &str { &n.text }

impl Cx<'static> {
    /// A type in a `library` block. Unknown names of one capital letter are type parameters.
    pub fn library_type(&mut self, t: &TyEx, generics: &mut Vec<S>) -> Result<types::Ty, Stop> {
        let mut unknown = |cx: &mut Self, t: &TyEx| -> Option<types::Ty> {
            if !t.args.is_empty() { return None }
            if let Some(t) = cx.user_type(&t.name) { return Some(t) }
            if t.name.len() <= 2 && t.name.starts_with(char::is_uppercase) { if !generics.contains(&t.name) { generics.push(t.name.clone()) } return Some(types::Ty::Param(t.name.clone())) }
            None
        };
        let r = types::from_ex(t, &mut |t| unknown(self, t));
        r.map_err(|(m, s)| stop(Diag::error(m, s)))
    }
}
