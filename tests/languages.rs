//! Runs the tests that are written in Ling itself: every language in `examples/` and
//! `tests/languages/` has its own, and the programs next to it.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const LING: &str = env!("CARGO_BIN_EXE_ling");
fn root(p: &str) -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join(p) }
fn run(cmd: &str, dir: &Path, args: &[&str]) -> Output { Command::new(cmd).args(args).current_dir(dir).env("NO_COLOR", "1").output().unwrap() }
fn text(o: &Output) -> String { format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)) }

#[test]
fn examples() {
    let mut bad = String::new();
    for d in std::fs::read_dir(root("examples")).unwrap() {
        let d = d.unwrap().path();
        for a in ["check", "test"] { let o = run(LING, &d, &[a]); if !o.status.success() { bad += &format!("{} {a}:\n{}\n", d.display(), text(&o)) } }
    }
    assert!(bad.is_empty(), "{bad}");
}

/// All `.ling` files in a folder and the folders in it.
fn definitions(dir: &Path, out: &mut Vec<PathBuf>) {
    for f in std::fs::read_dir(dir).unwrap() {
        let f = f.unwrap().path();
        if f.is_dir() { definitions(&f, out) } else if f.extension().is_some_and(|e| e == "ling") { out.push(f) }
    }
}

#[test]
fn languages() {
    let (mut files, mut bad, mut count) = (vec![], String::new(), 0);
    definitions(&root("tests/languages"), &mut files);
    for f in files {
        // `base.ling` is a part of the others and not a language
        if !std::fs::read_to_string(&f).unwrap().lines().any(|l| l.starts_with("language ")) { continue }
        count += 1;
        let name = f.file_name().unwrap().to_str().unwrap();
        for a in ["check", "test"] { let o = run(LING, f.parent().unwrap(), &["--language", name, a]); if !o.status.success() { bad += &format!("{} {a}:\n{}\n", f.display(), text(&o)) } }
    }
    assert!(count > 20, "only {count} languages were found");
    assert!(bad.is_empty(), "{bad}");
}

/// A compiler made with `ling build` works in an empty folder, and so do the programs that it makes.
#[test]
fn stand_alone() {
    let dir = std::env::temp_dir().join(format!("ling-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("pico");
    let o = run(LING, &root("examples/pico"), &["build", "-o", out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    std::fs::copy(root("examples/pico/shapes.pico"), dir.join("shapes.pico")).unwrap();
    let pico = out.to_str().unwrap();
    assert_eq!(text(&run(pico, &dir, &["run", "shapes.pico"])), "8.0\n");
    let o = run(pico, &dir, &["build", "shapes.pico", "-o", "shapes"]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(text(&run(dir.join("shapes").to_str().unwrap(), &dir, &[])), "8.0\n");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn new_languages_work() {
    let dir = std::env::temp_dir().join(format!("ling-new-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for from in ["tiny", "calculator", "typed", "indent", "dynamic"] {
        let o = run(LING, &dir, &["new", &format!("my{from}"), "--from", from]);
        assert!(o.status.success(), "{}", text(&o));
        let o = run(LING, &dir.join(format!("my{from}")), &["run", &format!("examples/hello.my{from}")]);
        assert!(o.status.success(), "{}", text(&o));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn messages() {
    let dir = root("examples/tiny");
    let f = std::env::temp_dir().join(format!("ling-message-{}.tiny", std::process::id()));
    std::fs::write(&f, "let count = 3;\nprint cuont;\n").unwrap();
    let o = run(LING, &dir, &["run", f.to_str().unwrap()]);
    let want = format!("Error: there is no `cuont` here\n   ╭─[{}:2:7]\n 2 │ print cuont;\n   │       ──┬──\n   │         ╰──── not declared\n───╯\n  help: did you mean `count`?\n", f.display());
    assert_eq!(text(&o), want);
    assert_eq!(o.status.code(), Some(1));
    std::fs::remove_file(&f).unwrap();
}
