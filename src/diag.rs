//! Source files, positions and error reports.
use ariadne::{Color, Config, IndexType, Label, Report, ReportKind, Source};
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

pub type S = Rc<str>;

/// A range of bytes in one source file.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Span {
    pub file: u32,
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn new(file: u32, start: usize, end: usize) -> Span {
        Span { file, start: start as u32, end: end.max(start) as u32 }
    }
    /// The range from the start of `self` to the end of `other`.
    pub fn to(self, other: Span) -> Span {
        if other.file != self.file || other.end < self.start { self } else { Span { end: other.end, ..self } }
    }
}

pub struct SourceFile {
    pub name: S,
    pub text: S,
}

thread_local! {
    static FILES: RefCell<Vec<Rc<SourceFile>>> = RefCell::new(vec![Rc::new(SourceFile { name: "<built in>".into(), text: "".into() })]);
}

pub fn add_file(name: &str, text: &str) -> u32 {
    FILES.with(|f| {
        f.borrow_mut().push(Rc::new(SourceFile { name: name.into(), text: text.into() }));
        f.borrow().len() as u32 - 1
    })
}
pub fn file(id: u32) -> Rc<SourceFile> {
    FILES.with(|f| f.borrow()[id as usize].clone())
}
pub fn text_of(s: Span) -> String {
    file(s.file).text.get(s.start as usize..s.end as usize).unwrap_or("").to_string()
}
/// Line and column, both counted from 1. Columns count characters.
pub fn line_col(s: Span) -> (usize, usize) {
    let f = file(s.file);
    let before = f.text.get(..s.start as usize).unwrap_or("");
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line, col)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level { Error, Warning, Info }

#[derive(Clone, Debug)]
pub struct Diag {
    pub level: Level,
    pub msg: String,
    pub span: Span,
    pub label: Option<String>,
    pub notes: Vec<(String, Span)>,
    pub helps: Vec<String>,
    pub fixes: Vec<(Span, String)>,
    pub code: Option<String>,
}

impl Diag {
    pub fn error(msg: impl Into<String>, span: Span) -> Diag {
        Diag { level: Level::Error, msg: msg.into(), span, label: None, notes: vec![], helps: vec![], fixes: vec![], code: None }
    }
    pub fn warning(msg: impl Into<String>, span: Span) -> Diag {
        Diag { level: Level::Warning, ..Diag::error(msg, span) }
    }
    pub fn label(mut self, l: impl Into<String>) -> Diag { self.label = Some(l.into()); self }
    pub fn note(mut self, n: impl Into<String>, s: Span) -> Diag { self.notes.push((n.into(), s)); self }
    pub fn help(mut self, h: impl Into<String>) -> Diag { self.helps.push(h.into()); self }

    /// The report as text, with the source lines it talks about.
    pub fn render(&self, color: bool) -> String {
        let kind = match self.level { Level::Error => ReportKind::Error, Level::Warning => ReportKind::Warning, Level::Info => ReportKind::Advice };
        if self.span.file == 0 {
            let mut s = format!("{}: {}\n", match self.level { Level::Error => "Error", Level::Warning => "Warning", Level::Info => "Info" }, self.msg);
            for h in &self.helps { s += &format!("  help: {h}\n") }
            return s;
        }
        let id = |s: Span| (file(s.file).name.to_string(), s.start as usize..(s.end.max(s.start + 1) as usize).min(file(s.file).text.len().max(s.start as usize)));
        let mut r = Report::build(kind, id(self.span)).with_message(&self.msg)
            .with_config(Config::default().with_index_type(IndexType::Byte).with_color(color));
        if let Some(c) = &self.code { r = r.with_code(c) }
        let main = match self.level { Level::Error => Color::Red, Level::Warning => Color::Yellow, Level::Info => Color::Blue };
        // labels in the order of the lines they talk about, those in the main file first
        let mut labels = vec![(self.span, self.label.as_deref().unwrap_or("here"), main)];
        for (n, s) in &self.notes { if s.file != 0 { labels.push((*s, n, Color::Cyan)) } else { r = r.with_note(n) } }
        labels.sort_by_key(|l| (l.0.file != self.span.file, l.0.file, l.0.start));
        for (s, m, c) in labels { r = r.with_label(Label::new(id(s)).with_message(m).with_color(c)) }
        let mut out = vec![];
        let names: Vec<u32> = std::iter::once(self.span.file).chain(self.notes.iter().map(|n| n.1.file)).filter(|f| *f != 0).collect();
        let cache = ariadne::sources(names.iter().map(|f| (file(*f).name.to_string(), file(*f).text.to_string())).collect::<Vec<_>>());
        let _ = Source::from("");
        let _ = r.finish().write(cache, &mut out);
        let mut out: String = String::from_utf8_lossy(&out).lines().map(|l| {
            let l = l.trim_end();
            // a little less empty space in the line that names the file
            if l.contains("─[ ") && l.contains(" ]") { l.replacen("─[ ", "─[", 1).replacen(" ]", "]", 1) } else { l.to_string() }
        }).filter(|l| !matches!(l.trim(), "" | "│" | "┆")).map(|l| l + "\n").collect();
        for h in &self.helps { out += &format!("  help: {h}\n") }
        out
    }
    pub fn short(&self) -> String {
        let (l, c) = line_col(self.span);
        let k = match self.level { Level::Error => "error", Level::Warning => "warning", Level::Info => "info" };
        format!("{}:{l}:{c}: {k}: {}", file(self.span.file).name, self.msg)
    }
    pub fn json(&self) -> String {
        let (l, c) = line_col(self.span);
        let (el, ec) = line_col(Span { start: self.span.end, ..self.span });
        let k = match self.level { Level::Error => "error", Level::Warning => "warning", Level::Info => "info" };
        format!("{{\"file\":{},\"line\":{l},\"column\":{c},\"end_line\":{el},\"end_column\":{ec},\"level\":\"{k}\",\"message\":{},\"help\":[{}]}}",
            quote(&file(self.span.file).name), quote(&self.msg), self.helps.iter().map(|h| quote(h)).collect::<Vec<_>>().join(","))
    }
}

/// A text as a JSON string.
pub fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o += "\\\"", '\\' => o += "\\\\", '\n' => o += "\\n", '\r' => o += "\\r", '\t' => o += "\\t",
            c if (c as u32) < 32 => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o + "\""
}

impl fmt::Display for Diag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.short()) }
}

pub type Res<T> = Result<T, Box<Diag>>;

pub fn err<T>(msg: impl Into<String>, span: Span) -> Res<T> { Err(Box::new(Diag::error(msg, span))) }

/// The names closest to `name`, best first, for "did you mean" hints.
pub fn similar<'a>(name: &str, options: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut v: Vec<(usize, &str)> = options.filter(|o| *o != name).filter_map(|o| {
        let d = distance(name, o);
        (d <= (name.chars().count().max(3) / 3).max(1)).then_some((d, o))
    }).collect();
    v.sort();
    v.dedup();
    v.into_iter().map(|x| x.1.to_string()).collect()
}
/// Edit distance; swapping two neighbouring letters counts as one mistake.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.to_lowercase().chars().collect(), b.to_lowercase().chars().collect());
    let mut d = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() { row[0] = i }
    for (j, x) in d[0].iter_mut().enumerate() { *x = j }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let sub = d[i - 1][j - 1] + (a[i - 1] != b[j - 1]) as usize;
            d[i][j] = sub.min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] { d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1) }
        }
    }
    d[a.len()][b.len()]
}
