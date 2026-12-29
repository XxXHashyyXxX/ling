//! `ling test`.
use crate::definition::ast::*;
use crate::diag::*;
use crate::driver::{Compiled, Language, Options};
use crate::meaning::interp::{Cx, Env, Stop, env};
use crate::meaning::value::*;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Runs a compiled program in a process of its own, so that a crash does not end the tests.
pub fn run(c: &Compiled, level: u32, input: &str) -> Result<(String, String, i32), String> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let f = std::env::temp_dir().join(format!("ling-{}-{}.ll", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::write(&f, &c.ir).map_err(|e| e.to_string())?;
    let mut p = Command::new(std::env::current_exe().map_err(|e| e.to_string())?).arg("__exec").arg(&f).arg(level.to_string()).args(c.libs.iter().map(|l| l.to_string()))
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let mut i = p.stdin.take().unwrap();
    let text = input.to_string();
    std::thread::spawn(move || { let _ = i.write_all(text.as_bytes()); });
    let o = p.wait_with_output().map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&f);
    Ok((String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned(), o.status.code().unwrap_or(-1)))
}

struct T<'a> { l: &'a Language, o: &'a Options, cx: Cx<'static> }

pub fn all(l: &Language, o: &Options, filter: Option<&str>, update: bool, color: bool) -> bool {
    let (mut ok, mut bad) = (0, 0);
    let mut say = |name: &str, r: Result<(), String>| match r {
        Ok(()) => { ok += 1; println!("ok   {name}") }
        Err(m) => { bad += 1; println!("FAIL {name}"); for l in m.lines() { println!("     {l}") } }
    };
    for t in &l.lang.def.tests {
        if filter.is_some_and(|f| !t.name.contains(f)) { continue }
        let mut x = T { l, o, cx: Cx::new(l.lang) };
        let rounds: Vec<Env> = match &t.each {
            None => vec![env(None)],
            Some((p, e)) => {
                let list = match x.cx.run(e, &env(None)) { Ok(v) => v, Err(d) => { say(&t.name, Err(d.render(color))); continue } };
                let mut out = vec![];
                for i in list.items() { let v = env(None); if let Ok(true) = x.cx.matches(p, i, &v) { out.push(v) } }
                out
            }
        };
        let r = rounds.iter().try_for_each(|v| t.steps.iter().try_for_each(|s| x.step(s, v).map_err(|m| format!("line {}: {m}", line_col(s.span).0))));
        say(&t.name, r);
    }
    for g in &l.lang.def.test_files {
        let (dir, pat) = g.rsplit_once('/').unwrap_or((".", g));
        let (a, b) = pat.split_once('*').unwrap_or((pat, ""));
        let mut files: Vec<_> = std::fs::read_dir(dir).map(|d| d.filter_map(|e| Some(e.ok()?.path())).collect()).unwrap_or_default();
        files.retain(|p: &std::path::PathBuf| p.file_name().is_some_and(|n| { let n = n.to_string_lossy(); n.len() >= a.len() + b.len() && n.starts_with(a) && n.ends_with(b) }));
        files.sort();
        for f in files { let name = f.to_string_lossy().trim_start_matches("./").to_string(); if filter.is_none_or(|x| name.contains(x)) { say(&name, one_file(l, o, &f, &name, update)) } }
    }
    println!("{ok} passed{}", if bad > 0 { format!(", {bad} failed") } else { String::new() });
    bad == 0
}

fn one_file(l: &Language, o: &Options, f: &Path, name: &str, update: bool) -> Result<(), String> {
    let text = std::fs::read_to_string(f).map_err(|e| e.to_string())?;
    let (kind, got) = match l.compile(name, &text, o) {
        Err(d) => ("err", d.iter().map(|d| d.render(false)).collect::<String>()),
        Ok(c) => { let input = std::fs::read_to_string(f.with_extension("in")).unwrap_or_default(); let (a, e, _) = run(&c, o.level, &input)?; ("out", a + &e) }
    };
    let want = f.with_extension(kind);
    if update { let _ = std::fs::remove_file(f.with_extension(if kind == "err" { "out" } else { "err" })); return std::fs::write(want, got).map_err(|e| e.to_string()) }
    let Ok(w) = std::fs::read_to_string(&want) else { return Err(format!("there is no `{}`; `ling test --update` creates it. The result is:\n{got}", want.display())) };
    same(&w, &got)
}
fn same(want: &str, got: &str) -> Result<(), String> { if want.trim_end() == got.trim_end() { Ok(()) } else { Err(format!("expected:\n{}\nbut got:\n{}", indent(want), indent(got))) } }
fn indent(s: &str) -> String { s.trim_end().lines().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n") }
fn messages(d: &[Diag]) -> String { d.iter().map(|d| format!("{}\n{}\n{}\n", d.msg, d.label.as_deref().unwrap_or(""), d.helps.join("\n"))).collect() }

impl T<'_> {
    fn text(&mut self, e: &Ex, v: &Env) -> Result<String, String> { let r = self.cx.run(e, v).map_err(|d| d.render(false))?; Ok(match &r { Val::Int(i) => i.to_string(), r => r.as_text().map(|s| s.to_string()).unwrap_or_else(|| self.cx.show(r)) }) }
    fn source(&mut self, s: &TestSrc, v: &Env) -> Result<String, String> { match s { TestSrc::Quote(q) => Ok(q.text.to_string()), TestSrc::Text(e) => self.text(e, v) } }
    fn compile(&mut self, s: &TestSrc, v: &Env) -> Result<Result<Compiled, Vec<Diag>>, String> { let t = self.source(s, v)?; Ok(self.l.compile("test", &t, self.o)) }
    fn piece(&mut self, s: &TestSrc, hint: Option<usize>) -> Result<(N, usize), String> {
        let TestSrc::Quote(q) = s else { return Err("this kind of test needs a quote between backticks".into()) };
        let t = self.l.lang.template(q, hint).map_err(|d| d.render(false))?;
        Ok((t.tree.clone(), t.rule))
    }
    fn core(&mut self, n: &N) -> Result<String, String> {
        match self.cx.deep(&Val::Node(n.clone())) { Ok(v) => { let mut s = String::new(); show_val(&v, &mut s, 0); Ok(s) } Err(s) => Err(self.cx.stop_diag(s, n.span).render(false)) }
    }
    fn runs(&mut self, s: &TestStep, v: &Env, input: &str) -> Result<(String, String, i32), String> {
        match self.compile(&s.source, v)? { Ok(c) => run(&c, self.o.level, input), Err(d) => Err(format!("it does not compile:\n{}", d.iter().map(|d| d.render(false)).collect::<String>())) }
    }
    fn step(&mut self, s: &TestStep, v: &Env) -> Result<(), String> {
        match &s.kind {
            TestKind::Prints(e) => { let w = self.text(e, v)?; let (a, b, _) = self.runs(s, v, "")?; same(&w, &(a + &b)) }
            TestKind::PrintsWithInput(i, e) => { let (i, w) = (self.text(i, v)?, self.text(e, v)?); let (a, b, _) = self.runs(s, v, &i)?; same(&w, &(a + &b)) }
            TestKind::Exits(e) => { let w = self.text(e, v)?; let r = self.runs(s, v, "")?; if r.2.to_string() == w { Ok(()) } else { Err(format!("the exit status is {}", r.2)) } }
            TestKind::Stops(e) => { let w = self.text(e, v)?; let r = self.runs(s, v, "")?; if r.2 != 0 && r.1.contains(&w) { Ok(()) } else { Err(format!("it ends with status {} and this message:\n{}", r.2, indent(&r.1))) } }
            TestKind::Accept => match self.compile(&s.source, v)? { Ok(_) => Ok(()), Err(d) => Err(d.iter().map(|d| d.render(false)).collect()) },
            TestKind::Reject(e) => { let w = self.text(e, v)?; match self.compile(&s.source, v)? { Ok(_) => Err("it compiles, but should not".into()), Err(d) if messages(&d).contains(&w) => Ok(()), Err(d) => Err(format!("no message contains “{w}”:\n{}", d.iter().map(|d| d.render(false)).collect::<String>())) } }
            TestKind::RejectAt(l, c) => match self.compile(&s.source, v)? { Ok(_) => Err("it compiles, but should not".into()), Err(d) if d.iter().any(|d| line_col(d.span) == (*l as usize, *c as usize)) => Ok(()), Err(d) => Err(format!("the errors are at {}", d.iter().map(|d| { let (l, c) = line_col(d.span); format!("{l}:{c}") }).collect::<Vec<_>>().join(", "))) },
            TestKind::Warns(e) => { let w = self.text(e, v)?; match self.compile(&s.source, v)? { Ok(c) if messages(&c.warnings).contains(&w) => Ok(()), Ok(c) => Err(format!("the warnings are:\n{}", messages(&c.warnings))), Err(d) => Err(d.iter().map(|d| d.render(false)).collect()) } }
            TestKind::ParseLike(o) => { let (a, r) = self.piece(&s.source, None)?; let (b, _) = self.piece(o, Some(r))?; let (a, b) = (self.core(&a)?, self.core(&b)?); if a == b { Ok(()) } else { Err(format!("they are read differently:\n  {a}\n  {b}")) } }
            TestKind::ParseAs(k) => {
                let (mut n, _) = self.piece(&s.source, self.l.lang.g.index.get(k.split('.').next().unwrap()).copied())?;
                loop { if *n.kind == **k { return Ok(()) } match n.parts.as_slice() { [(_, Val::Node(x))] => n = x.clone(), [(_, Val::List(l))] if l.len() == 1 && l[0].node().is_some() => n = l[0].node().unwrap().clone(), _ => return Err(format!("it is read as {}", n.kind)) } }
            }
            TestKind::TypeIs(w) => {
                let (n, _) = self.piece(&s.source, None)?;
                let (mut cx, _) = self.l.check(&n, "test", 0, self.o);
                if let Some(d) = cx.diags.iter().find(|d| d.level == Level::Error) { return Err(d.render(false)) }
                let t = match cx.infer(&n) { Ok(t) => t.ty, Err(Stop::Fail(d)) => return Err(d.render(false)), Err(_) => return Err("this has no type".into()) };
                let _ = cx.guess(0);
                let got = cx.zonk(&t).to_string();
                let bare = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
                if bare(&got) == bare(w) { Ok(()) } else { Err(format!("the type is {got}")) }
            }
            TestKind::OptimizesTo(o) => {
                let (a, r) = self.piece(&s.source, None)?;
                let (b, _) = self.piece(o, Some(r))?;
                let (mut cx, _) = self.l.check(&a, "test", 0, self.o);
                cx.ck.assume_pure = true;
                cx.ck.optimize = 2;
                let a = cx.optimize_node(&a).map_err(|s| cx.stop_diag(s, Span::default()).render(false))?;
                let (a, b) = (self.core(&a)?, self.core(&b)?);
                if a == b { Ok(()) } else { Err(format!("the result is\n  {a}\nand not\n  {b}")) }
            }
            TestKind::FormatsTo(_) => Err("not implemented yet: this version of Ling has no formatter".into()),
            TestKind::Expect(e) => { let r = self.cx.run(e, v).map_err(|d| d.render(false))?; if r.truthy() { Ok(()) } else { Err(format!("this is {}", self.cx.show(&r))) } }
        }
    }
}
