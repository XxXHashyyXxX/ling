//! Names and types, part 3: declarations, whole programs, and what helper code can ask.
use crate::typing::check::*;
use crate::diag::*;
use crate::meaning::interp::{Cx, R, Stop, env, fail};
use crate::typing::typed::*;
use crate::typing::types::Ty;
use crate::meaning::value::*;
use std::rc::Rc;

/// Whether the code of a construct builds a declaration.
fn declares(e: &crate::definition::ast::Ex) -> bool {
    use crate::definition::ast::ExK::*;
    match &*e.k {
        Make(n, _) => matches!(&**n, "Function" | "Class" | "Struct" | "Enum" | "Interface" | "Implement" | "Extend"),
        Block(v) => v.last().is_some_and(declares),
        If(_, a, b) => declares(a) || b.as_ref().is_some_and(declares),
        Match(_, v) => v.iter().any(|a| declares(&a.2)),
        List(v) => v.iter().any(declares),
        _ => false,
    }
}

impl<'l> Cx<'l> {
    fn guard(&mut self, r: R<()>) { if let Err(Stop::Fail(d)) = r { self.report(*d) } }
    fn no_async(&self, n: &N) -> R<()> {
        if n.get("async").truthy() { return fail("not implemented yet: `async` functions", n.span) }
        if n.get("generator").truthy() { return fail("not implemented yet: generators", n.span) }
        Ok(())
    }
    fn add_fn(&mut self, name: &str, node: &N, owner: Option<(u32, bool)>, library: bool) -> FnId {
        self.ck.funcs.push(FnInfo { name: name.into(), node: node.clone(), params: vec![], ptys: vec![], defaults: vec![], ret: Ty::Unit, scheme: Scheme::default(), stage: Stage::Todo, body: None, library, external: None, owner, module: self.ck.module, linkage_c: node.get("linkage").as_text().as_deref() == Some("c"), is_abstract: false });
        self.ck.funcs.len() - 1
    }
    fn type_params(&mut self, n: &N, id: &str) -> R<Vec<S>> {
        let mut out = vec![];
        for p in n.get("type_params").items() {
            let (name, bounds) = match p { Val::Node(p) => { let p = self.meaning(p)?; (p.get("name").as_text().unwrap_or("T".into()), p.get("bounds").items().to_vec()) } v => (v.as_text().unwrap_or("T".into()), vec![]) };
            let full: S = format!("{name}#{id}").as_str().into();
            self.ck.params.push((name, Ty::Param(full.clone())));
            let mut b = vec![];
            for x in bounds { b.push(self.type_val(&x, n.span)?) }
            if !b.is_empty() { self.ck.bounds.insert(full.clone(), b); }
            out.push(full);
        }
        Ok(out)
    }
    /// Reads the parameters and result of a function, so that others can call it.
    /// `me` is the type that a method works on.
    fn signature(&mut self, f: FnId, me: Option<Ty>) -> R<()> {
        let n = self.ck.funcs[f].node.clone();
        let mode = self.lang.conf.mode;
        let (library, external, is_abstract, owner) = { let i = &self.ck.funcs[f]; (i.library, i.external.is_some(), i.is_abstract, i.owner) };
        let any = matches!(mode, Mode::Dynamic | Mode::Gradual) && !library;
        let k = self.ck.params.len();
        let mut params: Vec<S> = vec![];
        if let Some(t) = &me { t.any(&mut |x| { if let Ty::Param(p) = x && !params.contains(p) { params.push(p.clone()) } false }); }
        for p in &params { self.ck.params.push((p.split('#').next().unwrap().into(), Ty::Param(p.clone()))) }
        params.extend(self.type_params(&n, &f.to_string())?);
        let old = std::mem::replace(&mut self.ck.self_ty, me.clone());
        let (mut vars, mut tys, mut defaults) = (vec![], vec![], vec![]);
        if let Some(t) = me && !owner.is_some_and(|o| o.1) {
            let v = self.new_var(&Name::new("self", n.span), t.clone(), false);
            self.ck.vars[v].used = true;
            vars.push(v); tys.push(t); defaults.push(None)
        }
        for p in n.get("params").items() {
            let Val::Node(p) = p else { return fail("a parameter has to be a `Param` node", n.span) };
            let p = self.meaning(p)?;
            let pn = self.name_part(&p, "name")?;
            if p.get("rest").truthy() { return fail("not implemented yet: parameters that take the rest of the arguments", p.span) }
            let t = match p.get("type") {
                Val::None if any => Ty::Any,
                Val::None if mode == Mode::Static && !library => return fail(format!("the parameter `{}` needs a type", pn.text), pn.span),
                Val::None => self.var(),
                v => self.type_val(v, p.span)?,
            };
            let v = self.new_var(&pn, t.clone(), true);
            vars.push(v); tys.push(t);
            defaults.push(p.get("default").node().cloned());
        }
        let ret = match n.get("result") {
            _ if &*n.kind == "Constructor" => Ty::Unit,
            Val::None if external || is_abstract || mode == Mode::Static && !library => Ty::Unit,
            Val::None if any => Ty::Any,
            Val::None => self.var(),
            v => self.type_val(v, n.span)?,
        };
        let i = &mut self.ck.funcs[f];
        (i.params, i.ptys, i.ret, i.defaults, i.scheme.params) = (vars, tys, ret, defaults, params);
        self.ck.params.truncate(k);
        self.ck.self_ty = old;
        Ok(())
    }
    fn declare_fn(&mut self, x: &Name, f: FnId, library: bool) -> R<()> {
        let m = self.ck.module;
        let funcs = &self.ck.funcs;
        let count = |f: FnId| funcs[f].node.get("params").items().len();
        let map = if library { &mut self.ck.library } else { &mut self.ck.modules[m].names };
        match map.get_mut(&x.text) {
            Some(Bind::Func(v)) if self.lang.conf.by_count && !v.iter().any(|g| count(*g) == count(f)) => v.push(f),
            Some(Bind::Func(v)) if !library => { let s = match funcs[v[0]].node.get("name") { Val::Name(n) => n.span, _ => Span::default() }; return Err(stop(Diag::error(format!("there are two functions called `{}`", x.text), x.span).note("the first one is here", s))) }
            _ => { map.insert(x.text.clone(), Bind::Func(vec![f])); }
        }
        Ok(())
    }

    /// Opens lists, exports and constructs that stand for declarations.
    fn spread(&mut self, n: &N, out: &mut Vec<N>) -> R<()> {
        let k = self.meaning(n)?;
        match &*k.kind {
            "Seq" => for x in k.get("items").items() { if let Val::Node(x) = x { let r = self.spread(x, out); self.guard(r) } },
            "Export" => {
                let i = out.len();
                if let Val::Node(x) = k.get("item") { self.spread(x, out)? }
                let m = self.ck.module;
                self.ck.modules[m].marks_exports = true;
                for x in &out[i..] {
                    let mut names = vec![x.get("name").as_text()];
                    if &*x.kind == "Enum" { for v in x.get("variants").items() { if let Val::Node(v) = v { names.push(self.meaning(v)?.get("name").as_text()) } } }
                    self.ck.modules[m].exported.extend(names.into_iter().flatten());
                }
            }
            _ => match self.lang.constructs.get(&k.kind).cloned() {
                Some(c) if c.ty.is_none() && c.scope.is_none() && c.lower.as_ref().is_some_and(declares) => {
                    let v = env(None);
                    for (p, x) in &k.parts { v.put(p, x.clone()) }
                    self.at.push((k.span, Some(k.clone())));
                    let r = self.run(c.lower.as_ref().unwrap(), &v);
                    self.at.pop();
                    let x = self.node_of(r?, k.span)?;
                    self.spread(&x, out)?
                }
                _ => out.push(k),
            },
        }
        Ok(())
    }
    /// Declares the types, functions and classes among the items, and gives back the rest.
    fn declare_all(&mut self, items: &[N], library: bool) -> Vec<N> {
        let mut flat: Vec<N> = vec![];
        for i in items { let r = self.spread(i, &mut flat); self.guard(r) }
        // imports first, then the names of types, then what is in them
        for n in &flat { if &*n.kind == "Import" { let r = self.import(n); self.guard(r) } }
        for n in &flat { let r = self.type_name(n); self.guard(r) }
        for n in &flat { let r = self.type_body(n, library); self.guard(r) }
        for n in &flat {
            if !matches!(&*n.kind, "Function" | "Extern") { continue }
            let r = (|| -> R<()> {
                self.no_async(n)?;
                let x = self.name_part(n, "name")?;
                let f = self.add_fn(&x.text, n, None, library);
                if &*n.kind == "Extern" { let symbol = n.get("symbol").as_text().unwrap_or(x.text.clone()); self.ck.funcs[f].external = Some((symbol, n.get("library").as_text(), n.get("variadic").truthy())) }
                self.declare_fn(&x, f, library)?;
                self.signature(f, None)
            })();
            self.guard(r)
        }
        flat.into_iter().filter(|n| !matches!(&*n.kind, "Import" | "Struct" | "Enum" | "Class" | "Interface" | "TypeAlias" | "Extern" | "Function" | "Implement" | "Extend")).collect()
    }
    fn type_name(&mut self, n: &N) -> R<()> {
        let kind = match &*n.kind { "Struct" => AdtKind::Struct, "Enum" => AdtKind::Enum, "Class" => AdtKind::Class, "Interface" => AdtKind::Interface, "TypeAlias" => {
            let x = self.name_part(n, "name")?;
            let mut ps = vec![];
            for p in n.get("type_params").items() { let p = match p { Val::Node(p) => self.meaning(p)?.get("name").as_text(), p => p.as_text() }; ps.extend(p) }
            if let Val::Node(t) = n.get("type") { self.ck.types.insert(x.text, TyDef::Alias(ps, t.clone())); }
            return Ok(());
        } _ => return Ok(()) };
        let x = self.name_part(n, "name")?;
        if let Some(TyDef::Adt(o)) = self.ck.types.get(&x.text) { let s = self.ck.adts[*o as usize].span; return Err(stop(Diag::error(format!("there are two types called `{}`", x.text), x.span).note("the first one is here", s))) }
        let id = self.ck.adts.len() as u32;
        self.ck.adts.push(Adt { name: x.text.clone(), kind, params: vec![], span: x.span, fields: vec![], variants: vec![], parent: None, interfaces: vec![], methods: vec![], ctor: None, is_abstract: n.get("abstract").truthy(), is_final: n.get("final").truthy() });
        self.ck.types.insert(x.text.clone(), TyDef::Adt(id));
        let m = self.ck.module;
        self.ck.modules[m].names.entry(x.text.clone()).or_insert(Bind::Class(id));
        let k = self.ck.params.len();
        let ps = self.type_params(n, &format!("T{id}"));
        self.ck.params.truncate(k);
        self.ck.adts[id as usize].params = ps?;
        Ok(())
    }
    fn member_fn(&mut self, n: &N, owner: Option<u32>, target: &Ty, library: bool) -> R<Option<S>> {
        let n = self.meaning(n)?;
        let name: S = match &*n.kind { "Method" | "Function" => self.name_part(&n, "name")?.text, "Constructor" => "constructor".into(), "Field" | "Nothing" => return Ok(None), k => return fail(format!("`{k}` cannot be a member of a type"), n.span) };
        self.no_async(&n)?;
        let f = self.add_fn(&name, &n, owner.map(|o| (o, n.get("static").truthy())), library);
        self.ck.funcs[f].is_abstract = n.get("body").is_none() || n.get("abstract").truthy();
        let interface = owner.filter(|o| self.ck.adts[*o as usize].kind == AdtKind::Interface);
        self.signature(f, Some(match interface { Some(i) => Ty::Param(format!("Self#{i}").as_str().into()), None => target.clone() }))?;
        if let Some(i) = interface { self.ck.bounds.insert(format!("Self#{i}").as_str().into(), vec![target.clone()]); }
        if &*n.kind == "Constructor" { let Some(o) = owner else { return fail("a constructor has to be inside a class", n.span) }; self.ck.adts[o as usize].ctor = Some(f); return Ok(None) }
        let key = (head(target), name.clone());
        if let Some(old) = self.ck.methods.get(&key) { let s = self.ck.funcs[*old].node.span; return Err(stop(Diag::error(format!("{target} already has a method `{name}`"), n.span).note("the first one is here", s))) }
        self.ck.methods.insert(key, f);
        if let Some(o) = owner { self.ck.adts[o as usize].methods.push((name.clone(), f)) }
        Ok(Some(name))
    }
    fn type_body(&mut self, n: &N, library: bool) -> R<()> {
        let k = self.ck.params.len();
        let r = match &*n.kind { "Implement" | "Extend" => self.implement(n, library), "Struct" | "Enum" | "Class" | "Interface" => self.members(n, library), _ => Ok(()) };
        self.ck.params.truncate(k);
        self.ck.self_ty = None;
        r
    }
    fn implement(&mut self, n: &N, library: bool) -> R<()> {
        let span = n.span;
        self.type_params(n, &format!("I{}", n.id))?;
        let t = self.type_val(n.get("type"), span)?;
        let mut t = self.zonk(&t);
        if let Ty::Adt(i, name, a) = &t && a.iter().any(|x| matches!(x, Ty::Var(_))) { t = Ty::Adt(*i, name.clone(), Rc::new(self.ck.adts[*i as usize].params.iter().map(|p| Ty::Param(p.clone())).collect())) }
        self.ck.self_ty = Some(t.clone());
        let owner = if let Ty::Adt(i, ..) = &t { Some(*i) } else { None };
        let mut have = vec![];
        for x in n.get("members").items() { if let Val::Node(x) = x { match self.member_fn(x, owner, &t, library) { Ok(m) => have.extend(m), Err(Stop::Fail(d)) => self.report(*d), Err(e) => return Err(e) } } }
        if &*n.kind == "Extend" { return Ok(()) }
        let i = self.type_val(n.get("interface"), span)?;
        let Ty::Adt(id, iname, _) = &i else { return fail("this is not an interface", span) };
        if self.ck.adts[*id as usize].kind != AdtKind::Interface { return fail(format!("`{iname}` is not an interface"), span) }
        self.ck.implemented.push((head(&t), *id));
        if let Some(o) = owner { self.ck.adts[o as usize].interfaces.push(i.clone()) }
        self.has_all(&t, *id, &have, span)
    }
    /// Whether a type has every method that an interface asks for.
    fn has_all(&mut self, t: &Ty, id: u32, have: &[S], span: Span) -> R<()> {
        for (m, f) in self.ck.adts[id as usize].methods.clone() {
            if !self.ck.funcs[f].is_abstract || have.contains(&m) || self.find_method(t, &m).is_some_and(|x| !self.ck.funcs[x.0].is_abstract) { continue }
            let (s, name) = (self.ck.funcs[f].node.span, self.ck.adts[id as usize].name.clone());
            return Err(stop(Diag::error(format!("{t} does not have the method `{m}` that `{name}` asks for"), span).note("it is described here", s)));
        }
        Ok(())
    }
    fn members(&mut self, n: &N, library: bool) -> R<()> {
        let span = n.span;
        let x = self.name_part(n, "name")?;
        let Some(TyDef::Adt(id)) = self.ck.types.get(&x.text).cloned() else { return Ok(()) };
        if self.ck.adts[id as usize].span != x.span { return Ok(()) }
        let at = id as usize;
        for p in self.ck.adts[at].params.clone() { self.ck.params.push((p.split('#').next().unwrap().into(), Ty::Param(p.clone()))) }
        let me = Ty::Adt(id, x.text.clone(), Rc::new(self.ck.adts[at].params.iter().map(|p| Ty::Param(p.clone())).collect()));
        self.ck.self_ty = Some(me.clone());
        for (p, t) in n.get("parents").items().iter().map(|t| (true, t)).chain(n.get("interfaces").items().iter().map(|t| (false, t))) {
            let t = self.type_val(t, span)?;
            let Ty::Adt(i, pn, _) = &t else { return fail(format!("{t} cannot be a parent"), span) };
            let a = &self.ck.adts[*i as usize];
            if a.is_final { return fail(format!("`{pn}` is final, so it cannot be extended"), span) }
            match a.kind {
                AdtKind::Interface => { self.ck.adts[at].interfaces.push(t.clone()); self.ck.implemented.push((head(&me), *i)) }
                AdtKind::Class if p && &*n.kind == "Class" && self.ck.adts[at].parent.is_none() => self.ck.adts[at].parent = Some(t.clone()),
                AdtKind::Class if p && &*n.kind == "Class" => return fail("not implemented yet: several parent classes", span),
                _ => return fail(format!("`{pn}` cannot be a parent"), span),
            }
        }
        for v in n.get("variants").items() {
            let Val::Node(v) = v else { continue };
            let v = self.meaning(v)?;
            let vn = self.name_part(&v, "name")?;
            let mut fs = vec![];
            for f in v.get("fields").items() {
                let Val::Node(f) = f else { fs.push((None, self.type_val(f, v.span)?)); continue };
                let f = self.meaning(f)?;
                if &*f.kind == "Field" { if self.array_sizes(f.get("type"))?.is_some() { return fail("not implemented yet: arrays with a fixed size as fields", f.span) } fs.push((f.get("name").as_text(), self.type_val(f.get("type"), f.span)?)) } else { fs.push((None, self.type_of_node(&f)?)) }
            }
            let k = self.ck.adts[at].variants.len() as u32;
            self.ck.adts[at].variants.push((vn.text.clone(), fs));
            let m = self.ck.module;
            self.ck.modules[m].names.insert(vn.text, Bind::Variant(id, k));
        }
        let any = matches!(self.lang.conf.mode, Mode::Dynamic | Mode::Gradual);
        for f in n.get("fields").items().iter().chain(n.get("members").items()) {
            let Val::Node(f) = f else { continue };
            let f = self.meaning(f)?;
            if &*f.kind != "Field" { continue }
            if f.get("static").truthy() { return fail("not implemented yet: static fields", f.span) }
            let fname = self.name_part(&f, "name")?;
            let t = match f.get("type") { Val::None if any => Ty::Any, Val::None if self.lang.conf.mode == Mode::Static => return fail(format!("the field `{}` needs a type", fname.text), f.span), Val::None => self.var(), t => { if self.array_sizes(t)?.is_some() { return fail("not implemented yet: arrays with a fixed size as fields", f.span) } self.type_val(t, f.span)? } };
            if self.ck.adts[at].fields.iter().any(|g| g.0 == fname.text) { return fail(format!("there are two fields called `{}`", fname.text), fname.span) }
            self.ck.adts[at].fields.push((fname.text, t, f.get("default").node().cloned()));
        }
        for x in n.get("members").items() { if let Val::Node(x) = x && let Err(e) = self.member_fn(x, Some(id), &me, library) { self.guard(Err(e)) } }
        if &*n.kind == "Class" && !self.ck.adts[at].is_abstract { for i in self.ck.adts[at].interfaces.clone() { if let Ty::Adt(i, ..) = i { self.has_all(&me, i, &[], x.span)? } } }
        Ok(())
    }
    fn import(&mut self, n: &N) -> R<()> {
        let path = match n.get("path") { Val::List(l) => l.iter().filter_map(|x| x.as_text()).map(|s| s.to_string()).collect::<Vec<_>>().join("/"), v => { let p = v.as_text().unwrap_or("".into()); if &*self.lang.conf.path_separator == "/" { p.to_string() } else { p.replace(&*self.lang.conf.path_separator, "/") } } };
        let me = self.ck.module;
        let from = self.ck.modules[me].path.clone();
        let Some(load) = self.ck.loader.clone() else { return fail("files cannot be imported here", n.span) };
        let Some((full, tree, diags)) = load(&path, &from) else { return Err(stop(Diag::error(format!("cannot find `{path}`"), n.span).help(format!("searched in: {}", self.lang.conf.search.iter().map(|s| &**s).collect::<Vec<_>>().join(", "))))) };
        for d in diags { self.report(d) }
        let Some(tree) = tree else { return Ok(()) };
        let id = match self.ck.modules.iter().position(|m| m.path == full) {
            Some(i) => { if !self.ck.modules[i].ready && !self.lang.conf.cycles { return fail(format!("`{path}` imports this file, directly or through others"), n.span) } i }
            None => {
                let i = self.ck.modules.len();
                self.ck.modules.push(Module { path: full, ..Module::default() });
                self.ck.module = i;
                let scopes = std::mem::replace(&mut self.ck.scopes, vec![vec![]]);
                let rest = self.declare_all(&[tree], false);
                self.ck.scopes = scopes;
                self.ck.modules[i].items = rest;
                self.ck.modules[i].ready = true;
                self.ck.module = me;
                i
            }
        };
        let hidden = |s: &Self, k: &S| s.ck.modules[id].marks_exports && !s.lang.conf.exports_all && !s.ck.modules[id].exported.contains(k);
        let names = n.get("names").items();
        for x in names {
            let (y, alias) = match x { Val::Node(x) => { let x = self.meaning(x)?; (self.name_part(&x, "name")?, x.get("alias").as_text()) } Val::Name(y) => (y.clone(), None), _ => continue };
            let Some(b) = self.ck.modules[id].names.get(&y.text).cloned() else {
                let mut d = Diag::error(format!("`{path}` has no `{}`", y.text), y.span);
                if let Some(q) = similar(&y.text, self.ck.modules[id].names.keys().map(|k| &**k)).first() { d = d.help(format!("did you mean `{q}`?")) }
                return Err(stop(d));
            };
            if hidden(self, &y.text) { return fail(format!("`{}` is not exported by `{path}`", y.text), y.span) }
            // the variants of an enum come with it
            if let Bind::Class(c) = b { for (k, v) in self.ck.adts[c as usize].variants.clone().into_iter().enumerate() { self.ck.modules[me].names.entry(v.0).or_insert(Bind::Variant(c, k as u32)); } }
            self.ck.modules[me].names.insert(alias.unwrap_or(y.text), b);
        }
        if let Some(a) = n.get("alias").as_text() { self.ck.modules[me].names.insert(a, Bind::Module(id)); }
        else if names.is_empty() { for (k, b) in self.ck.modules[id].names.clone() { if !hidden(self, &k) { self.ck.modules[me].names.entry(k).or_insert(b); } } }
        Ok(())
    }

    /// Checks a whole program: the library, declarations, then the code at the top level.
    pub fn program(&mut self, tree: &N, path: &str, libs: &[N], preludes: &[(N, S)]) -> Program {
        self.ck.modules.push(Module { path: path.into(), ..Module::default() });
        self.ck.scopes = vec![vec![]];
        self.ck.frames = vec![Frame::top()];
        self.declare_all(libs, true);
        for (p, file) in preludes {
            self.ck.modules[0].path = file.clone();
            let rest = self.declare_all(std::slice::from_ref(p), true);
            if let Some(n) = rest.first() { self.report(Diag::error("a prelude can only contain declarations", n.span)) }
        }
        // what the library declares is visible everywhere
        let names = std::mem::take(&mut self.ck.modules[0].names);
        for (k, b) in names { self.ck.library.entry(k).or_insert(b); }
        self.ck.modules[0] = Module { path: path.into(), ..Module::default() };
        let rest = self.declare_all(std::slice::from_ref(tree), false);
        self.ck.modules[0].items = rest;
        self.ck.modules[0].ready = true;
        let mut main = vec![];
        for m in (0..self.ck.modules.len()).rev() {
            self.ck.module = m;
            self.ck.scopes = vec![vec![]];
            let items = self.ck.modules[m].items.clone();
            // functions can use variables of the top level that are written below them
            self.ck.globals_later.clear();
            for n in &items { if matches!(&*n.kind, "Let" | "Const") && let Val::Name(x) = n.get("name") && x.mark == 0 && !self.ck.globals_later.contains_key(&x.text) { let t = self.open_type(); let v = self.new_var(x, t, true); self.ck.globals_later.insert(x.text.clone(), v); } }
            let list: Vec<Val> = items.iter().map(|n| Val::Node(n.clone())).collect();
            match self.items(&list, None, None) { Ok((v, _)) => main.extend(v), Err(Stop::Fail(d)) => self.report(*d), Err(_) => {} }
            for f in 0..self.ck.funcs.len() { if self.ck.funcs[f].module == m && !self.ck.funcs[f].library { let _ = self.ensure(f); } }
        }
        for f in 0..self.ck.funcs.len() { let _ = self.ensure(f); }
        let r = self.finish();
        self.guard(r);
        let entry = self.lang.conf.entry.clone().and_then(|e| self.entry(&e, tree));
        Program { main: te(K::Block(main), Ty::Unit, tree.span), entry }
    }
    /// Answers all questions that are still open. What cannot be decided becomes a whole number or an error.
    fn finish(&mut self) -> R<()> {
        self.guess(0)?;
        let mut rounds = 0;
        while !self.ck.pending.is_empty() && rounds < 100 {
            rounds += 1;
            let c = self.ck.pending.remove(0);
            let (t, span) = match &c {
                Cons::Bin { l, .. } => (l.clone(), None), Cons::Un { v, .. } => (v.clone(), None),
                Cons::Member { obj: t, span, .. } | Cons::Index { obj: t, span, .. } | Cons::Iter { src: t, span, .. } | Cons::Call { f: t, span, .. } => (t.clone(), Some(*span)),
            };
            if matches!(self.shallow(&t), Ty::Var(_)) {
                if let Some(s) = span { return Err(stop(Diag::error("the type of this cannot be worked out", s).help("give the variable or parameter a type"))) }
                let i = self.literal("integer");
                self.unify(&t, &i);
            }
            self.solve(&c)?;
            self.guess(0)?;
        }
        Ok(())
    }
    fn entry(&mut self, e: &str, tree: &N) -> Option<FnId> {
        let name = if self.lang.funcs.contains_key(e) {
            match self.call_named(&e.into(), vec![Val::Node(tree.clone())], tree.span) { Ok(v) => v.as_text()?, Err(Stop::Fail(d)) => { self.report(*d); return None } Err(_) => return None }
        } else { e.into() };
        let Some(Bind::Func(f)) = self.ck.modules[0].names.get(&name) else {
            let s = Span { end: tree.span.start + 1, ..tree.span };
            self.report(Diag::error(format!("the program has no function `{name}`, where it should start"), s));
            return None;
        };
        let f = f[0];
        if !self.ck.funcs[f].params.is_empty() { let s = self.ck.funcs[f].node.span; self.report(Diag::error(format!("`{name}` cannot have parameters, because the program starts there"), s)) }
        Some(f)
    }

    // ----- what helper code can ask -----

    pub fn semantic(&mut self, n: &str, args: Vec<Val>, span: Span) -> R<Val> {
        let arg = |i: usize| args.get(i).cloned().unwrap_or(Val::None);
        if args.is_empty() && n != "unknown" { return fail(format!("`{n}` needs a value"), span) }
        let var = |s: &Self| if let Val::Name(x) = &args[0] && let Some(Bind::Var(v)) = s.find(x) { Some(v) } else { None };
        macro_rules! node { ($i:expr) => {{ let v = arg($i); if v.is_none() { return fail(format!("`{n}` needs a node, but this is none"), span) } self.node_of(v, span)? }} }
        macro_rules! ty { ($i:expr) => {{ let v = arg($i); let t = self.type_val(&v, span)?; self.shallow(&t) }} }
        Ok(match n {
            "infer" => {
                if let Some(v) = var(self) { return Ok(Val::Type(self.zonk(&self.ck.vars[v].ty))) }
                let x = node!(0);
                let t = self.infer(&x)?;
                let ty = self.zonk(&t.ty);
                self.ck.cache.insert(x.id, t);
                Val::Type(ty)
            }
            "check" => { let x = node!(0); let t = ty!(1); let r = self.check(&x, &t)?; self.ck.cache.insert(x.id, r); Val::Unit }
            "type_of" => {
                if let Val::Name(_) = &args[0] { return Ok(Val::Type(var(self).map_or(Ty::Error, |v| self.zonk(&self.ck.vars[v].ty)))) }
                let x = node!(0);
                if let Some(t) = self.ck.node_ty.get(&x.id) { return Ok(Val::Type(self.zonk(t))) }
                // not checked before: try, without leaving anything behind
                let q = std::mem::replace(&mut self.ck.quiet, true);
                let (k, s) = (self.diags.len(), self.snapshot());
                let r = self.infer(&x).map(|t| self.zonk(&t.ty));
                self.ck.quiet = q;
                self.diags.truncate(k);
                self.restore(s);
                Val::Type(r.unwrap_or(Ty::Error))
            }
            "require" => { if !arg(0).truthy() { let at = arg(2).span().unwrap_or(self.here()); return fail(self.show(&arg(1)), at) } Val::Unit }
            "same" => { let (a, b) = (ty!(0), ty!(1)); if !self.unify(&a, &b) { return Err(self.mismatch(&b, &a, self.here())) } Val::Unit }
            "unknown" => Val::Type(self.var()),
            "resolve" => { let t = ty!(0); Val::Type(self.zonk(&t)) }
            "set_type" => { let t = ty!(1); let Some(v) = var(self) else { return fail("`set_type` needs a name that was declared in `scope`", span) }; let old = self.ck.vars[v].ty.clone(); if !self.unify(&old, &t) { return Err(self.mismatch(&t, &old, self.here())) } Val::Unit }
            "element_type" => { let x = node!(0); let t = self.infer(&x)?; let r = self.var(); self.solve(&Cons::Iter { src: t.ty.clone(), item: r.clone(), span: t.span })?; self.ck.cache.insert(x.id, t); Val::Type(self.zonk(&r)) }
            "common_type" => { let (a, b) = (ty!(0), ty!(1)); if self.converts(&b, &a) || self.is_subtype(&b, &a) { Val::Type(a) } else if self.converts(&a, &b) || self.is_subtype(&a, &b) { Val::Type(b) } else { Val::None } }
            "widens" => { let (a, b) = (ty!(0), ty!(1)); Val::Bool(self.converts(&a, &b) || matches!((&a, &b), (Ty::Int(x, s), Ty::Int(y, t)) if x < y && s == t) || matches!((&a, &b), (Ty::Float(x), Ty::Float(y)) if x < y)) }
            "ordered" => { let t = ty!(0); Val::Bool(t.is_num() || matches!(t, Ty::Text | Ty::Char | Ty::Any | Ty::Var(_))) }
            "implements" => { let (a, b) = (ty!(0), ty!(1)); Val::Bool(self.is_subtype(&a, &b)) }
            "variant" => Val::Data { ty: "variant".into(), variant: args[0].as_text().unwrap_or("".into()), fields: Rc::new(vec![]) },
            "type_called" | "as_type" => Val::Type(ty!(0)),
            "lookup" => { let x = match &args[0] { Val::Name(x) => x.clone(), v => Name::new(&v.as_text().unwrap_or("".into()), span) }; self.declaration(&x) }
            "similar" => { let all = self.visible(); Val::list(similar(&args[0].as_text().unwrap_or("".into()), all.iter().map(|s| &**s)).iter().map(|s| Val::text(s)).collect()) }
            "pure" | "readonly" => match &args[0] { Val::Node(x) => { let x = x.clone(); Val::Bool(self.is_pure(&x)?) } _ => Val::Bool(true) },
            "uses" | "count_uses" => {
                let (x, w) = if n == "uses" { (arg(0), arg(1)) } else { (self.current_function(), arg(0)) };
                let w = match &w { Val::Node(v) => self.meaning(v)?.get("name").as_text(), v => v.as_text() }.unwrap_or("".into());
                let k = count(&self.deep(&x)?, &w);
                if n == "uses" { Val::Bool(k > 0) } else { Val::Int(k) }
            }
            "cost" => { let x = self.deep(&arg(0))?; Val::Int(size(&x)) }
            "size_of" => Val::Int(match ty!(0) { Ty::Int(b, _) | Ty::Float(b) => (b as i128 + 7) / 8, Ty::Bool => 1, Ty::Char => 4, Ty::Any => 16, _ => 8 }),
            "live_variables" | "assigned" => return self.builtin_analysis(n, &args[0], span),
            _ => return fail(format!("not implemented yet: `{n}`"), span),
        })
    }
    pub fn type_field(&mut self, t: &Ty, f: &str, span: Span) -> R<Val> {
        let t = self.zonk(t);
        let tys = |v: &[Ty]| Val::list(v.iter().map(|t| Val::Type(t.clone())).collect());
        Ok(match (f, &t) {
            ("bits", Ty::Int(b, _) | Ty::Float(b)) => Val::Int(*b as i128),
            ("name", _) => Val::text(&t.to_string()),
            ("params", Ty::Fn(p, _)) => tys(p),
            ("result", Ty::Fn(_, r)) => Val::Type((**r).clone()),
            ("args", Ty::Adt(_, _, a)) => tys(a),
            ("item", Ty::List(a) | Ty::Ptr(a)) | ("inner", Ty::Opt(a)) => Val::Type((**a).clone()),
            ("fields", _) => Val::list(self.all_fields(&t).into_iter().map(|(n, t, _)| Val::Node(Node::core("Field", vec![("name".into(), Val::Name(Name::new(&n, span))), ("type".into(), Val::Type(t))], span))).collect()),
            _ => return fail(format!("{t} has no `{f}`"), span),
        })
    }
    pub fn type_method(&mut self, t: &Ty, m: &str, a: Vec<Val>, span: Span) -> R<Val> {
        let t = self.zonk(t);
        Ok(match m {
            "is_integer" => Val::Bool(t.is_int()),
            "is_float" => Val::Bool(t.is_float()),
            "is_signed" => Val::Bool(matches!(t, Ty::Int(_, true) | Ty::Float(_))),
            "has_unknowns" => Val::Bool(t.any(&mut |x| matches!(x, Ty::Var(_)))),
            "is_subtype_of" if !a.is_empty() => { let o = self.type_val(&a[0], span)?; Val::Bool(self.is_subtype(&t, &o)) }
            "field" if !a.is_empty() => { let n = a[0].as_text().unwrap_or("".into()); self.field_type(&t, &n).map_or(Val::None, Val::Type) }
            "without_empty" => match t { Ty::Opt(x) => Val::Type((*x).clone()), t => Val::Type(t) },
            _ => return fail(format!("a type has no method `{m}`"), span),
        })
    }

    // ----- side effects -----

    /// Whether an expression only calculates a value.
    pub fn is_pure(&mut self, n: &N) -> R<bool> {
        let m = self.meaning(n)?;
        Ok(match &*m.kind {
            "Assign" | "Update" | "Print" | "ReadLine" | "Append" | "Delete" | "Throw" | "Panic" | "Return" | "Break" | "Continue" | "While" | "Loop" | "DoWhile" | "ForEach" | "LlvmIR" | "New" | "Assert" | "Propagate" | "Let" | "Try" | "Defer" => false,
            "Intrinsic" => m.get("name").as_text().is_some_and(|n| n.starts_with("ling.")),
            "Call" => {
                for a in m.get("args").items() { if let Val::Node(a) = a && !self.is_pure(a)? { return Ok(false) } }
                let Val::Node(c) = m.get("callee") else { return Ok(false) };
                let c = self.meaning(c)?;
                match &*c.kind { "Lambda" => self.is_pure(&c)?, "Var" => { let b = self.ck.binds.get(&c.id).cloned().or_else(|| if let Val::Name(x) = c.get("name") { self.find(x) } else { None }); match b { Some(Bind::Func(f)) => self.fn_pure(f[0])?, Some(Bind::Variant(..)) => true, None => self.ck.assume_pure, _ => false } } _ => false }
            }
            "Lambda" => { let Val::Node(b) = m.get("body") else { return Ok(false) }; self.pure_body(b)? }
            "Var" => match self.ck.binds.get(&m.id).cloned() { Some(Bind::Func(f)) => self.fn_pure(f[0])?, _ => true },
            k if self.lang.constructs.contains_key(k) => {
                let c = self.lang.constructs[k].clone();
                let v = env(None);
                for (p, x) in &m.parts { v.put(p, x.clone()) }
                match self.eval(c.lower.as_ref().unwrap(), &v) { Ok(l) | Err(Stop::Return(l)) => { let l = self.node_of(l, m.span)?; self.is_pure(&l)? } Err(_) => false }
            }
            _ => {
                for (_, p) in &m.parts { match p { Val::Node(x) => if !self.is_pure(x)? { return Ok(false) }, Val::List(l) => for x in l.iter() { if let Val::Node(x) = x && !self.is_pure(x)? { return Ok(false) } }, _ => {} } }
                true
            }
        })
    }
    fn fn_pure(&mut self, f: FnId) -> R<bool> {
        if self.ck.funcs[f].external.is_some() { return Ok(false) }
        if let Some(p) = self.ck.pure_fns.get(&f) { return Ok(*p) }
        self.ck.pure_fns.insert(f, true); // recursion is judged by the rest of the body
        let r = match self.ck.funcs[f].node.clone().get("body") { Val::Node(b) => self.pure_body(b)?, _ => false };
        self.ck.pure_fns.insert(f, r);
        Ok(r)
    }
    /// `{ let y = x + 1; return y; }` is as good as an expression.
    fn pure_body(&mut self, b: &N) -> R<bool> {
        let b = self.meaning(b)?;
        let all = |s: &mut Self, ps: &[&str]| -> R<bool> { for p in ps { if let Val::Node(x) = b.get(p) && !s.pure_body(x)? { return Ok(false) } } Ok(true) };
        match &*b.kind {
            "Return" | "Let" => all(self, &["value"]),
            "If" => all(self, &["cond", "then", "otherwise"]),
            "Block" | "Seq" => { for x in b.get("items").items() { if let Val::Node(x) = x && !self.pure_body(x)? { return Ok(false) } } if let Val::Node(x) = b.get("result") { return self.pure_body(x) } Ok(true) }
            _ => self.is_pure(&b),
        }
    }

    // ----- values known while compiling -----

    /// The value of an expression, if it can be calculated now.
    pub fn constant(&mut self, n: &N) -> R<Val> {
        let m = self.meaning(n)?;
        let get = |s: &mut Self, p: &str| -> R<Val> { match m.get(p) { Val::Node(x) => s.constant(x), _ => Ok(Val::None) } };
        Ok(match &*m.kind {
            "IntLit" | "FloatLit" | "TextLit" | "BoolLit" | "CharLit" => m.get("value").clone(),
            "ListLit" | "TupleLit" => { let mut o = vec![]; for x in m.get("items").items() { let Val::Node(x) = x else { return Ok(Val::None) }; let v = self.constant(x)?; if v.is_none() { return Ok(Val::None) } o.push(v) } Val::list(o) }
            "Neg" => match get(self, "value")? { Val::Int(i) => Val::Int(-i), Val::Float(f) => Val::Float(-f), _ => Val::None },
            "Not" => match get(self, "value")? { Val::Bool(b) => Val::Bool(!b), _ => Val::None },
            "StaticEval" | "Annotate" => get(self, "value")?,
            "If" | "Block" if m.get("items").items().len() <= 1 => self.run_const(&m)?.unwrap_or(Val::None),
            "Var" => {
                let Val::Name(x) = m.get("name") else { return Ok(Val::None) };
                if let Some(e) = self.ck.calls.last().and_then(|f| f.iter().rev().find(|e| e.0 == x.text)) { return Ok(e.1.clone()) }
                match self.find(x) { Some(Bind::Var(v)) => match self.ck.consts.get(&v).cloned() { Some(n) => self.constant(&n)?, None => Val::None }, _ => Val::None }
            }
            "Call" => {
                let Val::Node(c) = m.get("callee") else { return Ok(Val::None) };
                let c = self.meaning(c)?;
                let Val::Name(x) = c.get("name") else { return Ok(Val::None) };
                let Some(Bind::Func(f)) = self.find(x) else { return Ok(Val::None) };
                let f = f[0];
                if self.ck.funcs[f].library || !self.fn_pure(f)? { return Ok(Val::None) }
                let node = self.ck.funcs[f].node.clone();
                let mut frame = vec![];
                for (a, p) in m.get("args").items().iter().zip(node.get("params").items()) {
                    let (Val::Node(a), Val::Node(p)) = (a, p) else { return Ok(Val::None) };
                    let v = self.constant(a)?;
                    if v.is_none() { return Ok(v) }
                    frame.push((self.meaning(p)?.get("name").as_text().unwrap_or("".into()), v));
                }
                if frame.len() != node.get("params").items().len() || self.ck.calls.len() > 500 { return Ok(Val::None) }
                self.steps += 100;
                if self.steps > 10_000_000 { return fail("this takes too long to calculate while compiling", m.span) }
                let Val::Node(b) = node.get("body") else { return Ok(Val::None) };
                self.ck.calls.push(frame);
                let r = self.run_const(b);
                self.ck.calls.pop();
                r?.unwrap_or(Val::None)
            }
            k if Self::is_binary(k) || k == "And" || k == "Or" => { let (a, b) = (get(self, "left")?, get(self, "right")?); self.calculate(k, &a, &b) }
            _ => Val::None,
        })
    }
    fn calculate(&self, k: &str, a: &Val, b: &Val) -> Val {
        let int = |v: Option<i128>| v.map_or(Val::None, Val::Int);
        match (k, a, b) {
            (_, Val::None, _) | (_, _, Val::None) => Val::None,
            ("And", Val::Bool(a), Val::Bool(b)) => Val::Bool(*a && *b),
            ("Or", Val::Bool(a), Val::Bool(b)) => Val::Bool(*a || *b),
            ("Eq", ..) => Val::Bool(a.same(b)),
            ("Ne", ..) => Val::Bool(!a.same(b)),
            (_, Val::Int(x), Val::Int(y)) => {
                let (x, y) = (*x, *y);
                let r = match k {
                    "Add" => x.checked_add(y), "Sub" => x.checked_sub(y), "Mul" => x.checked_mul(y), "Pow" if (0..127).contains(&y) => x.checked_pow(y as u32),
                    "BitAnd" => Some(x & y), "BitOr" => Some(x | y), "BitXor" => Some(x ^ y),
                    "Lt" => return Val::Bool(x < y), "Le" => return Val::Bool(x <= y), "Gt" => return Val::Bool(x > y), "Ge" => return Val::Bool(x >= y),
                    "Shl" if (0..64).contains(&y) => Some(x << y), "Shr" if (0..64).contains(&y) => Some(x >> y),
                    _ if y == 0 => None,
                    "Div" if !self.lang.conf.floor => Some(x / y), "Div" | "FloorDiv" => Some(x.div_euclid(y) - (y < 0 && x.rem_euclid(y) != 0) as i128),
                    "Rem" => Some(x % y), "Mod" => Some((x % y + y) % y),
                    _ => None,
                };
                // a result that does not fit is left to the program, which knows what to do then
                int(r.filter(|r| i64::try_from(*r).is_ok()))
            }
            (_, Val::Float(x), Val::Float(y)) => match k { "Add" => Val::Float(x + y), "Sub" => Val::Float(x - y), "Mul" => Val::Float(x * y), "Div" => Val::Float(x / y), "Lt" => Val::Bool(x < y), "Le" => Val::Bool(x <= y), "Gt" => Val::Bool(x > y), "Ge" => Val::Bool(x >= y), _ => Val::None },
            ("Add" | "Concat", Val::Text(x), Val::Text(y)) => Val::text(&format!("{x}{y}")),
            _ => Val::None,
        }
    }
    /// Runs the body of a pure function: `Some` once a value is given back.
    fn run_const(&mut self, b: &N) -> R<Option<Val>> {
        let b = self.meaning(b)?;
        Ok(match &*b.kind {
            "Return" => match b.get("value") { Val::Node(v) => Some(self.constant(v)?), _ => Some(Val::Unit) },
            "Block" | "Seq" => {
                let mut nodes: Vec<&Val> = b.get("items").items().iter().collect();
                nodes.push(b.get("result"));
                let nodes: Vec<&N> = nodes.into_iter().filter_map(|v| v.node()).collect();
                for (i, x) in nodes.iter().enumerate() {
                    let r = self.run_const(x)?;
                    if r.is_some() && (i + 1 == nodes.len() || matches!(&*self.meaning(x)?.kind, "Return" | "If")) { return Ok(r) }
                }
                None
            }
            "If" => {
                let Val::Node(c) = b.get("cond") else { return Ok(None) };
                match self.constant(c)? { Val::Bool(y) => match b.get(if y { "then" } else { "otherwise" }) { Val::Node(x) => self.run_const(x)?, _ => None }, _ => Some(Val::None) }
            }
            "Let" if !self.ck.calls.is_empty() => { let v = match b.get("value") { Val::Node(v) => self.constant(v)?, _ => Val::None }; let n = b.get("name").as_text().unwrap_or("".into()); self.ck.calls.last_mut().unwrap().push((n, v)); None }
            _ => Some(self.constant(&b)?),
        })
    }
}

fn count(v: &Val, name: &str) -> i128 { match v { Val::Node(n) => (&*n.kind == "Var" && n.get("name").as_text().as_deref() == Some(name)) as i128 + n.parts.iter().map(|p| count(&p.1, name)).sum::<i128>(), Val::List(l) => l.iter().map(|x| count(x, name)).sum(), _ => 0 } }
fn size(v: &Val) -> i128 { match v { Val::Node(n) => (match &*n.kind { "Call" => 5, "While" | "ForEach" | "Loop" => 10, "Div" | "Rem" | "Mod" => 4, "Mul" => 2, _ => 1 }) + n.parts.iter().map(|p| size(&p.1)).sum::<i128>(), Val::List(l) => l.iter().map(size).sum(), _ => 0 } }
