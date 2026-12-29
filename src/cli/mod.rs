//! The `ling` command, and the command line of every compiler that is built with it.
mod lint;
mod show;
mod testing;

use crate::definition::ast::Def;
use crate::codegen::backend;
use crate::diag::*;
use crate::driver::{self, Compiled, Language, Load, Options};
use clap::{Arg, ArgAction, ArgMatches, Command};
use std::collections::HashMap;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const MARK: &[u8; 16] = b"\0LING-LANGUAGE-1";
/// Files that are packed into a compiler have this in front, so that they cannot be mixed up with files of the user.
const PACKED: &str = "<language>";

type Out = Result<i32, Vec<Diag>>;
fn say(m: impl Into<String>) -> Vec<Diag> { vec![Diag::error(m, Span::default())] }

#[derive(Clone, Copy, PartialEq)]
enum Style { Full, Short, Json }
fn print(d: &[Diag], style: Style) {
    let color = std::io::stderr().is_terminal() && std::env::var("NO_COLOR").is_err();
    for x in d { match style { Style::Full => eprint!("{}", x.render(color)), Style::Short => eprintln!("{}", x.short()), Style::Json => eprintln!("{}", x.json()) } }
}

pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().collect();
    // a program that `ling test` or `ling repl` runs in its own process
    if args.get(1).is_some_and(|a| a == "__exec") {
        let ir = std::fs::read_to_string(&args[2]).unwrap();
        let libs: Vec<S> = args[4..].iter().map(|s| S::from(s.as_str())).collect();
        return match backend::run(&ir, args[3].parse().unwrap(), &libs) { Ok(()) => 0, Err(d) => { eprint!("{}", d.render(false)); 101 } };
    }
    let r = match unpack() { Some(files) => compiler(files, &args), None => ling(&args) };
    r.unwrap_or_else(|d| { print(&d, Style::Full); 1 })
}

// ----- a compiler in one file: this program, followed by the files of a language -----

fn pack(def: &Def) -> Vec<u8> {
    let mut b = vec![];
    let mut put = |s: &str| { b.extend((s.len() as u64).to_le_bytes()); b.extend(s.as_bytes()) };
    let dir = Path::new(&def.files[0].0).parent().unwrap_or(Path::new("")).to_path_buf();
    for (p, t) in &def.files { let q = Path::new(p); put(&q.strip_prefix(&dir).unwrap_or(q).to_string_lossy()); put(t) }
    let n = b.len() as u64;
    b.extend(n.to_le_bytes());
    b.extend(MARK);
    b
}
fn unpack() -> Option<Vec<(String, String)>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(std::env::current_exe().ok()?).ok()?;
    let end = f.seek(SeekFrom::End(-24)).ok()?;
    let mut t = [0u8; 24];
    f.read_exact(&mut t).ok()?;
    if &t[8..] != MARK { return None }
    let n = u64::from_le_bytes(t[..8].try_into().unwrap());
    f.seek(SeekFrom::Start(end.checked_sub(n)?)).ok()?;
    let mut b = vec![0; n as usize];
    f.read_exact(&mut b).ok()?;
    let mut out = vec![];
    let mut i = 0;
    let mut get = || -> Option<String> { let n = u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?) as usize; let s = String::from_utf8(b.get(i + 8..i + 8 + n)?.to_vec()).ok()?; i += 8 + n; Some(s) };
    while let Some(p) = get() { out.push((p, get()?)) }
    Some(out)
}
/// The bytes of this program without a language behind it.
fn own() -> Result<Vec<u8>, String> {
    let mut b = std::fs::read(std::env::current_exe().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    if b.ends_with(MARK) { let k = b.len() - 24; let n = u64::from_le_bytes(b[k..k + 8].try_into().unwrap()) as usize; b.truncate(k - n) }
    Ok(b)
}

fn compiler(files: Vec<(String, String)>, args: &[String]) -> Out {
    let first = PathBuf::from(format!("{PACKED}/{}", files[0].0));
    let map: HashMap<PathBuf, String> = files.into_iter().map(|(p, t)| (PathBuf::from(format!("{PACKED}/{p}")), t)).collect();
    let load: Load = Rc::new(move |p| if p.starts_with(PACKED) { map.get(p).cloned() } else { std::fs::read_to_string(p).ok() });
    let def = crate::definition::reader::read(&first, &*load, &mut vec![]).map_err(|d| vec![*d])?;
    let name = command_name(&def);
    let mut c = Command::new(name.clone()).version(version(&def)).about(format!("The {} compiler, made with Ling", def.name)).subcommand_required(true).arg_required_else_help(true)
        .subcommand(program(Command::new("run").about("compile a program in memory and run it"), &def))
        .subcommand(outputs(program(Command::new("build").about("make an executable"), &def)))
        .subcommand(program(Command::new("check").about("only report mistakes"), &def))
        .subcommand(common(Command::new("repl").about("type programs line by line"), &def))
        .subcommand(Command::new("explain").about("explain an error").arg(Arg::new("CODE")));
    for n in ["fmt", "lsp"] { c = c.subcommand(Command::new(n).about("not implemented yet").hide(true)) }
    let m = match c.try_get_matches_from(args) { Ok(m) => m, Err(e) => { let _ = e.print(); return Ok(e.exit_code()) } };
    let (cmd, m) = m.subcommand().unwrap();
    if matches!(cmd, "fmt" | "lsp") { return Err(say(format!("not implemented yet: `{cmd}`"))) }
    if cmd == "explain" { return explain(&def, m) }
    let l = driver::language(&first, load, &given(m, &def))?;
    work(cmd, m, &l)
}
fn command_name(def: &Def) -> String { setting(def, "name").unwrap_or_else(|| def.name.to_lowercase()) }
fn setting(def: &Def, n: &str) -> Option<String> { def.header.iter().find(|s| &*s.name == n).and_then(|s| crate::syntax::grammar::words(Some(s)).first().map(|x| x.to_string())) }
fn version(def: &Def) -> String { setting(def, "version").unwrap_or("0.1.0".into()) }

// ----- options -----

fn common(c: Command, def: &Def) -> Command {
    let mut c = c.arg(Arg::new("O").short('O').value_name("LEVEL").help("how much to optimize: 0, 1, 2 or 3").value_parser(["0", "1", "2", "3", "s"]).default_value("2"))
        .arg(Arg::new("messages").long("messages").value_parser(["full", "short", "json"]).default_value("full").help("the format of messages"))
        .arg(Arg::new("allow").long("allow").value_name("CODE").action(ArgAction::Append).help("turn a warning off"))
        .arg(Arg::new("deny").long("deny").value_name("CODE").action(ArgAction::Append).help("turn a warning into an error"));
    for (n, ty, _, about) in &def.options {
        let a = Arg::new(n.to_string()).long(n.to_string()).help(about.clone());
        c = c.arg(match &*ty.name { "bool" => a.num_args(0..=1).require_equals(true).default_missing_value("true").value_parser(["true", "false"]), "list" => a.action(ArgAction::Append), _ => a });
    }
    c
}
fn program(c: Command, def: &Def) -> Command { common(c.arg(Arg::new("FILE").required(true)), def) }
fn outputs(c: Command) -> Command {
    c.arg(Arg::new("o").short('o').value_name("OUT").help("where to write the result"))
        .arg(Arg::new("emit").long("emit").value_parser(["llvm", "asm"]).help("write an intermediate stage instead"))
        .arg(Arg::new("object").long("object").action(ArgAction::SetTrue).help("write an object file, without linking"))
        .arg(Arg::new("target").long("target").value_name("TRIPLE").help("build for another system; needs --object or --emit"))
}
fn given(m: &ArgMatches, def: &Def) -> Vec<(String, String)> {
    def.options.iter().filter_map(|(n, ..)| m.try_get_many::<String>(n).ok().flatten().map(|v| (n.to_string(), v.cloned().collect::<Vec<_>>().join(",")))).collect()
}
fn options(m: &ArgMatches) -> (Options, Style) {
    let many = |n: &str| m.get_many::<String>(n).map(|v| v.cloned().collect()).unwrap_or_default();
    let level = match m.get_one::<String>("O").map(|s| s.as_str()) { Some("s") => 2, Some(x) => x.parse().unwrap(), None => 2 };
    let style = match m.get_one::<String>("messages").map(|s| s.as_str()) { Some("short") => Style::Short, Some("json") => Style::Json, _ => Style::Full };
    (Options { level, allow: many("allow"), deny: many("deny") }, style)
}
fn read(path: &str) -> Result<String, Vec<Diag>> { std::fs::read_to_string(path).map_err(|e| say(format!("cannot read `{path}`: {e}"))) }

// ----- what both do -----

fn compile(l: &Language, m: &ArgMatches) -> Result<Option<(Compiled, Options, String)>, Vec<Diag>> {
    let path = m.get_one::<String>("FILE").unwrap().clone();
    let (o, style) = options(m);
    match l.compile(&path, &read(&path)?, &o) {
        Ok(c) => { print(&c.warnings, style); Ok(Some((c, o, path))) }
        Err(d) => { let max = crate::syntax::grammar::words(crate::syntax::grammar::setting(&l.lang.def, "diagnostics", "max_errors")).first().and_then(|n| n.parse().ok()).unwrap_or(20); print(&d[..d.len().min(max)], style); if d.len() > max { eprintln!("… and {} more", d.len() - max) } Ok(None) }
    }
}
fn work(cmd: &str, m: &ArgMatches, l: &Language) -> Out {
    if cmd == "repl" { return repl(l, m) }
    let Some((c, o, path)) = compile(l, m)? else { return Ok(1) };
    match cmd {
        "check" => { println!("{path}: no problems found"); Ok(0) }
        "run" => { backend::run(&c.ir, o.level, &c.libs).map_err(|d| vec![*d])?; Ok(0) }
        _ => build(m, &c, &o, &path),
    }
}
fn build(m: &ArgMatches, c: &Compiled, o: &Options, path: &str) -> Out {
    let one = |d: Box<Diag>| vec![*d];
    let target = m.get_one::<String>("target").map(|s| s.as_str());
    let out = |ext: &str| m.get_one::<String>("o").map(PathBuf::from).unwrap_or_else(|| Path::new(path).with_extension(ext));
    if let Some(e) = m.get_one::<String>("emit") {
        let t = if e == "llvm" { backend::optimized(&c.ir, o.level, target) } else { backend::assembly(&c.ir, o.level, target) }.map_err(one)?;
        let f = out(if e == "llvm" { "ll" } else { "s" });
        std::fs::write(&f, t).map_err(|e| say(format!("cannot write `{}`: {e}", f.display())))?;
        return Ok(0);
    }
    if m.get_flag("object") { backend::object(&c.ir, o.level, target, &out("o")).map_err(one)?; return Ok(0) }
    if target.is_some() { return Err(say("not implemented yet: linking for another system; use `--object` and link the result there")) }
    let dir = std::env::temp_dir().join(format!("ling-build-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| say(e.to_string()))?;
    let obj = dir.join("program.o");
    let r = backend::object(&c.ir, o.level, None, &obj).and_then(|_| backend::link(&obj, &c.libs, &out(std::env::consts::EXE_EXTENSION)));
    let _ = std::fs::remove_dir_all(&dir);
    r.map(|_| 0).map_err(one)
}
fn explain(def: &Def, m: &ArgMatches) -> Out {
    match m.get_one::<String>("CODE") {
        Some(c) => match def.explains.iter().find(|e| *e.0 == **c) { Some(e) => println!("{}", e.1.trim()), None => return Err(say(format!("there is no explanation for `{c}`"))) },
        None => for e in &def.explains { println!("{}", e.0) },
    }
    Ok(0)
}

/// Line by line. All lines so far are compiled as one program; only new output is shown.
fn repl(l: &Language, m: &ArgMatches) -> Out {
    let (o, style) = options(m);
    let (mut done, mut shown) = (String::new(), 0);
    let mut open = String::new();
    let tty = std::io::stdin().is_terminal();
    println!("{} — type :help for help, :quit to leave", l.lang.def.name);
    loop {
        if tty { print!("{}", if open.is_empty() { "> " } else { ". " }); let _ = std::io::stdout().flush(); }
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) == 0 { return Ok(0) }
        let t = line.trim();
        if open.is_empty() && t.is_empty() { continue }
        if let Some(c) = t.strip_prefix(':').filter(|_| open.is_empty()) {
            let (c, rest) = c.split_once(' ').unwrap_or((c, ""));
            match c {
                "quit" | "q" => return Ok(0),
                "clear" => { done.clear(); shown = 0 }
                "load" => match std::fs::read_to_string(rest) { Ok(t) => { open = t; } Err(e) => { println!("{e}"); continue } },
                "tree" | "core" => { let (t, d) = l.parse("input", &format!("{rest}\n")); match t { Some(t) if c == "tree" => print!("{}", show::tree(&t)), Some(t) => { let mut cx = crate::meaning::interp::Cx::new(l.lang); if let Ok(v) = cx.deep(&crate::meaning::value::Val::Node(t)) { let mut s = String::new(); crate::meaning::value::show_val(&v, &mut s, 0); println!("{s}") } } None => print(&d, style) } continue }
                _ => { println!(":tree CODE  how it is read\n:core CODE  what it means\n:load FILE  add a file\n:clear      forget everything\n:quit       leave"); continue }
            }
            if open.is_empty() { continue }
        } else { open += &line }
        let count = |a: char, b: char| open.matches(a).count() > open.matches(b).count();
        if (count('{', '}') || count('(', ')') || count('[', ']')) && !t.is_empty() { continue }
        let next = format!("{done}{open}");
        match l.compile("input", &next, &o) {
            Err(d) => print(&d[..1], style),
            Ok(c) => match testing::run(&c, o.level, "") {
                Ok((a, e, _)) => { print!("{}", a.get(shown..).unwrap_or(&a)); if e.is_empty() { shown = a.len(); done = next } else { eprint!("{e}") } }
                Err(e) => println!("{e}"),
            },
        }
        open.clear();
    }
}

// ----- ling -----

/// The definition to work on: the one that was named, or the one in the current folder.
fn find(args: &[String]) -> Result<PathBuf, Vec<Diag>> {
    for (i, a) in args.iter().enumerate() {
        if a == "--language" && let Some(p) = args.get(i + 1) { return Ok(p.into()) }
        if let Some(p) = a.strip_prefix("--language=") { return Ok(p.into()) }
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(".").map(|d| d.filter_map(|e| Some(PathBuf::from(e.ok()?.file_name()))).filter(|p| p.extension().is_some_and(|e| e == "ling") && std::fs::read_to_string(p).is_ok_and(|t| t.lines().any(|l| l.starts_with("language ")))).collect()).unwrap_or_default();
    found.sort();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(vec![Diag::error("there is no language definition in this folder", Span::default()).help("`ling new NAME` creates one, and `--language FILE` uses one from another place")]),
        _ => Err(vec![Diag::error(format!("there are several languages here: {}", found.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().join(", ")), Span::default()).help("choose one with `--language FILE`")]),
    }
}
fn ling(args: &[String]) -> Out {
    let file = find(args);
    // options of the language become options of `ling run` too
    let def = file.as_ref().ok().and_then(|f| crate::definition::reader::read(f, &|p| std::fs::read_to_string(p).ok(), &mut vec![]).ok()).unwrap_or_default();
    let mut c = Command::new("ling").version(env!("CARGO_PKG_VERSION")).about("Makes programming languages").subcommand_required(true).arg_required_else_help(true)
        .arg(Arg::new("language").long("language").global(true).value_name("FILE").help("the definition to use; the default is the one in the current folder"))
        .subcommand(Command::new("new").about("create a folder with a small working language").arg(Arg::new("NAME").required(true)).arg(Arg::new("from").long("from").value_parser(["tiny", "calculator", "typed", "indent", "dynamic"]).default_value("tiny").help("what to start with")))
        .subcommand(common(Command::new("check").about("look for mistakes in the definition"), &def))
        .subcommand(program(Command::new("run").about("compile a program and run it"), &def))
        .subcommand(common(Command::new("repl").about("type programs line by line"), &def))
        .subcommand(common(Command::new("test").about("run the tests of the language"), &def).arg(Arg::new("NAME").help("only tests whose name contains this")).arg(Arg::new("update").long("update").action(ArgAction::SetTrue).help("write the current results to the .out and .err files")))
        .subcommand(Command::new("build").about("build a stand-alone compiler for the language").arg(Arg::new("o").short('o').value_name("OUT")))
        .subcommand(program(Command::new("show").about("show a program at one stage").arg(Arg::new("STAGE").required(true).value_parser(["tokens", "tree", "names", "types", "core", "llvm", "asm"])), &def).arg(Arg::new("before").long("before").action(ArgAction::SetTrue).help("core before the optimizations of the language")))
        .subcommand(program(Command::new("trace").about("show which optimizations of the language were used"), &def))
        .subcommand(Command::new("explain").about("explain a message of the language").arg(Arg::new("CODE")));
    for n in ["fmt", "editor", "doc"] { c = c.subcommand(Command::new(n).about("not implemented yet").hide(true).arg(Arg::new("x").num_args(0..).allow_hyphen_values(true))) }
    let m = match c.try_get_matches_from(args) { Ok(m) => m, Err(e) => { let _ = e.print(); return Ok(e.exit_code()) } };
    let (cmd, m) = m.subcommand().unwrap();
    match cmd {
        "new" => return new(m.get_one::<String>("NAME").unwrap(), m.get_one::<String>("from").unwrap()),
        "fmt" | "editor" | "doc" => return Err(vec![Diag::error(format!("not implemented yet: `ling {cmd}`"), Span::default()).help("docs/status.md lists what this version of Ling can do")]),
        _ => {}
    }
    let file = file?;
    if cmd == "explain" { return explain(&def, m) }
    let l = driver::language(&file, driver::from_disk(), &given(m, &def))?;
    print(&l.notes, Style::Full);
    // what would be ignored is always said
    if cmd != "check" { print(&lint::check(&l).into_iter().filter(|d| d.level == Level::Warning && d.msg.contains(" yet")).collect::<Vec<_>>(), Style::Full) }
    match cmd {
        "check" => {
            let d = lint::check(&l);
            print(&d, options(m).1);
            let bad = d.iter().filter(|d| d.level == Level::Error).count();
            if d.is_empty() && l.notes.is_empty() { println!("{}: no problems found", file.display()) }
            Ok((bad > 0) as i32)
        }
        "test" => Ok(!testing::all(&l, &options(m).0, m.get_one::<String>("NAME").map(|s| s.as_str()), m.get_flag("update"), false) as i32),
        "build" => {
            let bad: Vec<Diag> = lint::check(&l).into_iter().filter(|d| d.level == Level::Error).collect();
            if !bad.is_empty() { return Err(bad) }
            let def = &l.lang.def;
            let name = command_name(def);
            let out = m.get_one::<String>("o").map(PathBuf::from).unwrap_or_else(|| Path::new(".").join(format!("{name}{}", std::env::consts::EXE_SUFFIX)));
            let mut b = own().map_err(say)?;
            b.extend(pack(def));
            let _ = std::fs::remove_file(&out);
            std::fs::write(&out, b).map_err(|e| say(format!("cannot write `{}`: {e}", out.display())))?;
            #[cfg(unix)]
            { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o755)); }
            println!("Built {} ({name} {})", out.display(), version(def));
            Ok(0)
        }
        "show" => stage(&l, m),
        "trace" => {
            let Some((c, ..)) = compile(&l, m)? else { return Ok(1) };
            if c.trace.is_empty() { println!("no optimization of the language was used") }
            // place, rule, before, after
            type Row = (String, String, String, String);
            let rows: Vec<Row> = c.trace.iter().map(|(s, block, i, a, b)| {
                let place = if s.file == 0 { "library".into() } else { let (l, c) = line_col(*s); format!("{}:{l}:{c}", file_name(*s)) };
                (place, if *i > 0 { format!("{block} rule {i}") } else { format!("pass {block}") }, a.clone(), b.clone())
            }).collect();
            let w = |f: &dyn Fn(&Row) -> usize| rows.iter().map(f).max().unwrap_or(0);
            let (a, b, d) = (w(&|r| r.0.chars().count()), w(&|r| r.1.chars().count()), w(&|r| r.2.chars().count()).min(60));
            for r in &rows { println!("{:<a$}  {:<b$}  {:<d$}  =>  {}", r.0, r.1, r.2, r.3) }
            Ok(0)
        }
        _ => work(cmd, m, &l),
    }
}
fn file_name(s: Span) -> S { file(s.file).name.clone() }
fn stage(l: &Language, m: &ArgMatches) -> Out {
    let path = m.get_one::<String>("FILE").unwrap();
    let stage = m.get_one::<String>("STAGE").unwrap().as_str();
    let text = read(path)?;
    let (o, _) = options(m);
    if stage == "tokens" {
        let text = text.replace("\r\n", "\n");
        let id = add_file(path, &text);
        for (a, b, k) in crate::syntax::parse::Parser::new(&l.lang.g, l.lang, &text, id, &[]).words() { let (l, c) = line_col(Span::new(id, a, b)); println!("{:<8} {k:<10} {}", format!("{l}:{c}"), &text[a..b]) }
        return Ok(0);
    }
    if matches!(stage, "llvm" | "asm") {
        let c = l.compile(path, &text, &o)?;
        print!("{}", if stage == "llvm" { backend::optimized(&c.ir, o.level, None) } else { backend::assembly(&c.ir, o.level, None) }.map_err(|d| vec![*d])?);
        return Ok(0);
    }
    let (t, d) = l.parse(path, &text);
    let Some(t) = t else { return Err(d) };
    match stage {
        "tree" => print!("{}", show::tree(&t)),
        "core" => { let (n, _) = l.core(&t, path, &o, !m.get_flag("before"))?; let list = if &*n.kind == "Seq" && n.syntax.as_ref().is_some_and(|s| s.from.0 == 0) || &*n.kind == "Seq" { n.get("items").items().to_vec() } else { vec![crate::meaning::value::Val::Node(n)] }; for x in list { let mut s = String::new(); crate::meaning::value::show_val(&x, &mut s, 0); println!("{s}") } }
        s => print!("{}", show::typed(l, &t, path, s == "names", &o)?),
    }
    Ok(0)
}

fn new(name: &str, from: &str) -> Out {
    let dir = Path::new(name);
    if dir.exists() { return Err(say(format!("`{name}` exists already"))) }
    let id = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !id.starts_with(|c: char| c.is_alphabetic()) || !id.chars().all(|c| c.is_alphanumeric() || c == '_') { return Err(say(format!("`{id}` cannot be the name of a language; use letters, digits and `_`"))) }
    macro_rules! start { ($n:literal) => { (include_str!(concat!("../../examples/", $n, "/", $n, ".ling")), include_str!(concat!("../../examples/", $n, "/hello.", $n)), $n) } }
    let (def, hello, old) = match from { "calculator" => start!("calculator"), "typed" => start!("typed"), "indent" => start!("indent"), "dynamic" => start!("dynamic"), _ => start!("tiny") };
    let title = |s: &str| { let mut c = s.chars(); c.next().unwrap().to_uppercase().collect::<String>() + c.as_str() };
    let def = def.replace(&format!("language {}", title(old)), &format!("language {}", title(&id))).replace(&format!(".{old}\""), &format!(".{}\"", id.to_lowercase()));
    let ext = id.to_lowercase();
    let write = |p: PathBuf, t: &str| std::fs::write(&p, t).map_err(|e| say(format!("cannot write `{}`: {e}", p.display())));
    std::fs::create_dir_all(dir.join("examples")).map_err(|e| say(format!("cannot create `{name}`: {e}")))?;
    write(dir.join(format!("{id}.ling")), &def)?;
    write(dir.join("examples").join(format!("hello.{ext}")), hello)?;
    let (a, b) = (format!("{id}.ling"), format!("examples/hello.{ext}"));
    let w = a.len().max(b.len()) + 2;
    println!("Created {name}/\n  {a:<w$}the language\n  {b:<w$}a program");
    Ok(0)
}
