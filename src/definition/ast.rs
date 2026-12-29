//! What a `.ling` file contains, after reading and before using it.
use crate::diag::{Span, S};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Pat { pub k: PatK, pub span: Span }

/// A grammar pattern.
#[derive(Clone, Debug)]
pub enum PatK {
    Lit { text: S, soft: bool },
    Ref { name: S, case: Option<S>, args: Vec<Pat> },
    /// Character classes and layout words: `digit`, `end`, `newline`, …
    Word(S),
    /// `until(…)`, `same(…)`, `indented(…)`, `aligned(…)`, `category(…)`
    Call(S, Vec<Pat>),
    Range(char, char),
    Seq(Vec<Pat>),
    Alt(Vec<Pat>),
    Opt(Box<Pat>),
    Star(Box<Pat>),
    Plus(Box<Pat>),
    List { item: Box<Pat>, sep: Box<Pat>, min: usize, trailing: Trailing },
    Label(S, Box<Pat>),
    And(Box<Pat>),
    Not(Box<Pat>),
    Joined,
    Without(Box<Pat>, Vec<S>),
    Except(Box<Pat>, Box<Pat>),
    Else(Box<Pat>, Ex),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Trailing { Forbid, Allow, Require }

#[derive(Clone, Debug)]
pub struct Case { pub name: S, pub pat: Pat, pub when: Option<Ex>, pub meaning: Option<Ex>, pub rank: i8, pub span: Span }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fix { Left, Right, None, Chain, Prefix, Postfix }

#[derive(Clone, Debug)]
pub struct OpEntry { pub words: Vec<S>, pub case: Option<S>, pub meaning: Option<Ex>, pub span: Span }

#[derive(Clone, Debug)]
pub struct OpLevel { pub fix: Fix, pub entries: Vec<OpEntry> }

#[derive(Clone, Debug)]
pub struct Rule { pub name: S, pub title: Option<S>, pub params: Vec<S>, pub tight: bool, pub single: bool, pub cases: Vec<Case>, pub table: Vec<OpLevel>, pub span: Span }

#[derive(Clone, Debug)]
pub enum Conv { None, Int(Option<S>, u32), Float(Option<S>), Text(Option<S>, Option<S>), Char(Option<S>, Option<S>), Func(S) }

#[derive(Clone, Debug)]
pub struct TokenDef { pub name: S, pub pat: Option<Pat>, pub scan: Option<S>, pub conv: Conv, pub span: Span }

#[derive(Clone, Debug)]
pub enum Skip { Pat(Pat), Nested(S, S), Doc(Pat) }

/// A type as written in helper code and settings: `list<int>`, `(A) -> B`, `T?`.
#[derive(Clone, Debug, PartialEq)]
pub struct TyEx { pub name: S, pub args: Vec<TyEx>, pub span: Span }

#[derive(Clone, Debug)]
pub struct Ex { pub k: Rc<ExK>, pub span: Span }

#[derive(Clone, Debug)]
pub struct Arg { pub name: Option<S>, pub value: Ex }

#[derive(Clone, Debug)]
pub enum Piece { Text(S), Code(Ex) }

#[derive(Clone, Debug)]
pub struct Quote { pub rule: Option<S>, pub text: S, pub span: Span, pub id: usize }

/// Helper code.
#[derive(Clone, Debug)]
pub enum ExK {
    Int(i128), Float(f64), Bool(bool), None, Unit,
    Str(Vec<Piece>),
    Var(S),
    /// A name with a capital used as a value: a kind of node, an enum variant.
    Cap(S),
    /// `Name(…)`: builds a node, or an enum variant or record.
    Make(S, Vec<Arg>),
    Call(Ex, Vec<Arg>),
    Field(Ex, S, bool),
    Index(Ex, Ex),
    Range(Option<Ex>, Option<Ex>, bool),
    List(Vec<Ex>), Tuple(Vec<Ex>), Map(Vec<(Ex, Ex)>),
    Comp { item: Ex, pat: HPat, source: Ex, cond: Option<Ex> },
    Lambda(Vec<HPat>, Ex),
    If(Ex, Ex, Option<Ex>),
    Match(Ex, Vec<(HPat, Option<Ex>, Ex)>),
    Block(Vec<Ex>),
    Bin(&'static str, Ex, Ex),
    Not(Ex), Neg(Ex),
    Is(Ex, HPat),
    Quote(Quote),
    Attempt(Ex),
    Report(Box<ReportEx>),
    Let(HPat, Ex), Var2(S, Ex), Set(Ex, Ex),
    For(HPat, Ex, Ex), While(Ex, Ex), Return(Option<Ex>), Break, Continue,
    // inside `scope { … }`
    Declare(Ex, bool), Visit(Ex), Inside(Ex),
}

#[derive(Clone, Debug)]
pub struct ReportEx { pub level: &'static str, pub msg: Ex, pub at: Option<Ex>, pub notes: Vec<(Ex, Option<Ex>)>, pub helps: Vec<Ex>, pub fixes: Vec<(Ex, Ex)>, pub code: Option<Ex>, pub label: Option<Ex> }

/// Patterns in helper code.
#[derive(Clone, Debug)]
pub enum HPat {
    Any, Bind(S), Value(Ex), Some(Box<HPat>), None,
    Node { name: S, args: Option<Vec<(Option<S>, HPat)>> },
    List(Vec<HPat>, Option<Option<S>>),
    Tuple(Vec<HPat>),
    Quote(Quote),
}

#[derive(Clone, Debug)]
pub struct Param { pub name: S, pub ty: TyEx, pub default: Option<Ex> }

#[derive(Clone, Debug)]
pub struct Func { pub name: S, pub params: Vec<Param>, pub result: Option<TyEx>, pub body: Ex, pub memo: bool, pub span: Span }

#[derive(Clone, Debug)]
pub struct Construct { pub name: S, pub params: Vec<Param>, pub scope: Option<Ex>, pub ty: Option<Ex>, pub lower: Option<Ex>, pub span: Span }

#[derive(Clone, Debug)]
pub struct Rewrite { pub from: HPat, pub to: Ex, pub when: Option<Ex>, pub span: Span }

#[derive(Clone, Debug)]
pub struct Optimize { pub name: S, pub stage: S, pub level: u32, pub strategy: S, pub rules: Vec<Rewrite>, pub costs: Vec<(HPat, Ex)>, pub span: Span }

#[derive(Clone, Debug)]
pub struct Hook { pub func: Func, pub stage: S, pub level: u32, pub code: Option<S> }

#[derive(Clone, Debug)]
pub struct Analysis { pub name: S, pub param: S, pub forward: bool, pub start: Ex, pub join: Ex, pub at: Vec<(HPat, Ex)>, pub span: Span }

/// `name(arg): value, value { sub settings }`
#[derive(Clone, Debug)]
pub struct Setting { pub name: S, pub arg: Option<S>, pub values: Vec<Ex>, pub sub: Vec<Setting>, pub span: Span }

#[derive(Clone, Debug)]
pub enum Conversion { Implicit, Explicit, Code(Ex) }

#[derive(Clone, Debug)]
pub enum Lib {
    Prelude(S, Span), Module(S, S, Span), Include(S, Span),
    Extern { name: S, symbol: S, params: Vec<(S, TyEx)>, result: Option<TyEx>, library: Option<S>, variadic: bool, span: Span },
    Func { name: S, params: Vec<(S, TyEx)>, result: Option<TyEx>, body: Ex, span: Span },
}

#[derive(Clone, Debug)]
pub enum TestSrc { Quote(Quote), Text(Ex) }

#[derive(Clone, Debug)]
pub enum TestKind {
    Prints(Ex), PrintsWithInput(Ex, Ex), Exits(Ex), Stops(Ex), Accept, Reject(Ex), RejectAt(u32, u32), Warns(Ex),
    ParseLike(TestSrc), ParseAs(S), TypeIs(String), OptimizesTo(TestSrc), FormatsTo(TestSrc), Expect(Ex),
}

/// The name of a case of an enum, and its parts.
pub type EnumCase = (S, Vec<Param>);

#[derive(Clone, Debug)]
pub struct TestStep { pub source: TestSrc, pub kind: TestKind, pub span: Span }

#[derive(Clone, Debug)]
pub struct Test { pub name: String, pub each: Option<(HPat, Ex)>, pub steps: Vec<TestStep>, pub span: Span }

/// A complete language definition.
#[derive(Clone, Debug, Default)]
pub struct Def {
    pub name: String,
    pub header: Vec<Setting>,
    pub rules: Vec<Rule>,
    pub tokens: Vec<TokenDef>,
    pub skips: Vec<Skip>,
    pub reserved: Vec<S>,
    pub recover: Vec<(S, Vec<S>)>,
    pub settings: std::collections::HashMap<String, Vec<Setting>>,
    pub user_types: Vec<(S, Vec<S>, TyEx, Span)>,
    pub literals: Vec<(S, TyEx)>,
    pub conversions: Vec<(TyEx, TyEx, Conversion, Span)>,
    pub funcs: Vec<Func>,
    pub records: Vec<(S, Vec<Param>)>,
    pub enums: Vec<(S, Vec<EnumCase>)>,
    pub constructs: Vec<Construct>,
    pub optimizes: Vec<Optimize>,
    pub passes: Vec<Hook>,
    pub checks: Vec<Hook>,
    pub analyses: Vec<Analysis>,
    pub library: Vec<Lib>,
    pub tests: Vec<Test>,
    pub test_files: Vec<S>,
    pub options: Vec<(S, TyEx, Ex, String)>,
    pub explains: Vec<(S, String)>,
    /// Everything that was read, so that `ling build` can put it into the compiler.
    pub files: Vec<(String, String)>,
    pub span: Span,
}
