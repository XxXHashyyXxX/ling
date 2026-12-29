# A bigger language

In the [first tutorial](first-language.md) you made a small language without type annotations. Here you make **Pico**: a typed language with structs, enums, pattern matching, methods, generics, errors as values, several files, and checks and optimizations of its own. Plan a weekend. Each part leaves you with a language that works.

A Pico program:

```rust
import { sqrt } from "math";

struct Point { x: Float, y: Float }

enum Shape {
  Circle(Point, Float),
  Polygon([Point]),
}

impl Point {
  fn distance(self, other: Point) -> Float {
    let dx = self.x - other.x;
    let dy = self.y - other.y;
    sqrt(dx * dx + dy * dy)
  }
}

fn outline(shape: Shape) -> Float {
  match shape {
    Circle(_, r) => 2.0 * 3.14159 * r,
    Polygon(points) => {
      let mut total = 0.0;
      for i in 0..length(points) {
        total += points[i].distance(points[(i + 1) % length(points)]);
      }
      total
    },
  }
}

fn main() {
  let square = Polygon([Point { x: 0.0, y: 0.0 }, Point { x: 2.0, y: 0.0 },
                        Point { x: 2.0, y: 2.0 }, Point { x: 0.0, y: 2.0 }]);
  print(outline(square));      // 8.0
}
```

## Part 1: Files and settings

```text
pico/
  pico.ling
  syntax.ling
  semantics.ling
  extras.ling
  lib/prelude.pico
  tests/
```

`pico.ling`:

```ling
language Pico {
  files: "*.pico"
  version: "0.1.0"
}

use "syntax.ling"
use "semantics.ling"
use "extras.ling"
```

`semantics.ling`:

```ling
types {
  mode: static
  type Int   = i64
  type Float = f64
  type Bool  = bool
  type Text  = text
  type Option<T>    = option<T>
  type Result<T, E> = result<T, E>
  literal integer: Int
  literal decimal: Float
}

names {
  variables: after
  functions: anywhere
  shadowing: allow
  unused: warn
}

behavior {
  entry: "main"
  memory: gc
  errors: results
  overflow: trap
}
```

`mode: static` means that function parameters and fields need types and local variables do not. `errors: results` means that errors are ordinary values.

## Part 2: Declarations

`syntax.ling`:

```ling
rule Program = items:Item*

rule Item {
  Fn     = "fn" name:Name generics:Generics? "(" params:Param,* ")" ("->" result:Type)? body:Block
         => Function(name, params, body, result: result, type_params: generics)
  Struct = "struct" name:Name generics:Generics? "{" fields:list(FieldDecl, ",", trailing: allow) "}"
         => Struct(name, fields, type_params: generics)
  Enum   = "enum" name:Name generics:Generics? "{" variants:list(VariantDecl, ",", trailing: allow) "}"
         => Enum(name, variants, type_params: generics)
  Impl   = "impl" type:Type "{" members:MethodDecl* "}"
         => Extend(type, members)
  Import = "import" "{" names:ImportItem,+ "}" "from" path:String ";"
         => Import(path, names: names)
}

rule Generics    = "<" items:GenericParam,+ ">"              => items
rule GenericParam = name:Name                                => TypeParam(name)
rule Param       = name:Name ":" type:Type                   => Param(name, type: type)
rule FieldDecl   = name:Name ":" type:Type                   => Field(name, type)
rule VariantDecl = name:Name ("(" parts:Type,+ ")")?         => Variant(name, parts)
rule ImportItem  = name:Name                                 => ImportName(name)

rule MethodDecl  = "fn" name:Name "(" "self" ("," params:Param,+)? ")" ("->" result:Type)? body:Block
                 => Method(name, params, body, result: result)

rule Type {
  Named    = name:Name                                       => TypeName(name)
  Applied  = name:Name "<" args:Type,+ ">"                   => AppliedType(TypeName(name), args)
  List     = "[" item:Type "]"                               => ListType(item)
  Function = "fn" "(" params:Type,* ")" "->" result:Type     => FunctionType(params, result)
}
```

`params:Param,+` is inside an optional group. If the group is missing, `params` is an empty list.

## Part 3: Statements and expressions

A Pico block can end with an expression, which becomes the value of the block. So a block has statements and an optional last value:

```ling
rule Block = "{" body:Stmt* result:Expr? "}"                 => Block(body, result)

rule Stmt {
  Let    = "let" mutable:"mut"? name:Name (":" type:Type)? "=" value:Expr ";"
         => Let(name, value, type: type, mutable: mutable)
  Set    = target:Expr "=" value:Expr ";"                    => Assign(target, value)
  Add    = target:Expr "+=" value:Expr ";"                   => Update(target, Add, value)
  While  = "while" cond:Cond body:Block                      => While(cond, body)
  For    = "for" name:Name "in" source:Cond body:Block       => ForEach(name, source, body)
  Return = "return" value:Expr? ";"                          => Return(value)
  Break  = "break" ";"                                       => Break()
  Do     = value:Expr ";"
  prefer Flow = value:(Expr.If | Expr.Match)
}

rule Expr {
  Int    = value:Integer                                     => IntLit(value)
  Float  = value:Decimal                                     => FloatLit(value)
  Text   = value:String                                      => TextLit(value)
  True   = "true"                                            => BoolLit(true)
  False  = "false"                                           => BoolLit(false)
  Self   = "self"                                            => Self()
  Var    = name:Name                                         => Var(name)
  List   = "[" items:list(Expr, ",", trailing: allow) "]"    => ListLit(items)
  Record = type:Name "{" fields:Init,* "}"                   => RecordLit(TypeName(type), fields)
  Get    = object:Expr "." name:Name                         => Get(object, name)
  Index  = object:Expr "[" index:Expr "]"                    => Index(object, index)
  Call   = callee:Expr "(" args:Expr,* ")"                   => Call(callee, args)
  Lambda = "|" params:LambdaParam,* "|" body:Expr            => Lambda(params, body)
  If     = "if" cond:Cond then:Block ("else" otherwise:(Block | Expr.If))?
         => If(cond, then, otherwise)
  Match  = "match" value:Cond "{" arms:list(Arm, ",", trailing: allow) "}"
         => Match(value, arms)
  Braces = body:Block
  Group  = "(" inner:Expr ")"                                => inner

  operators {
    left    "||"
    left    "&&"
    none    "==", "!=", "<", "<=", ">", ">="
    none    ".." => Range
    left    "+", "-"
    left    "*", "/", "%"
    prefix  "-", "!"
    postfix "?" => Propagate
  }
}

rule Init        = name:Name ":" value:Expr                  => FieldInit(name, value)
rule LambdaParam = name:Name (":" type:Type)?                => Param(name, type: type)
rule Cond        = value:(Expr without Expr.Record)
```

Three things deserve attention:

- **`Cond`** is an expression that is not a struct literal. Without it, `if ready { … }` could be read as "if" followed by the struct `ready { … }`. This is a well-known trap, and `ling check` would have found it.
- **`prefer Flow`** says that an `if` at the start of a statement is a statement of its own, so it needs no `;`.
- **`Block(body, result)`** passes the last value separately. `Block` accepts it as an optional second part.

## Part 4: Matching

```ling
rule Arm = pattern:Pattern ("if" guard:Expr)? "=>" body:Expr => Arm(pattern, body, guard: guard)

rule Pattern {
  Any     = "_"                                              => AnyPattern()
  Number  = value:Integer                                    => ValuePattern(IntLit(value))
  Text    = value:String                                     => ValuePattern(TextLit(value))
  Bind    = name:Name                                        => BindPattern(name)
  Variant = name:Name "(" parts:Pattern,+ ")"                => VariantPattern(name, parts)
}
```

`Bind` and a variant without parts look the same: is `None` a new name or the variant? Core's `BindPattern` checks whether the name is a known variant, and treats it as one if so.

Leave out a case, and the compiler you made says what is missing:

```text
Error: this match does not cover every case
   ╭─[shapes.pico:21:3]
21 │   match shape {
   │   ─────┬─────
   │        ╰── missing: Polygon(_)
───╯
```

You already have a language that runs the program at the top of this page, apart from `sqrt`.

## Part 5: A library

Add to `semantics.ling`:

```ling
modules {
  style: files
  search: ".", "lib"
}

library {
  include std.runtime.text                  // parse_int, split, upper, …
  prelude "lib/prelude.pico"
  module "math" = "lib/math.pico"

  fn print(value: T)              = Print(value)
  fn length(xs: list<T>) -> Int   = Length(xs)
  fn push(xs: list<T>, x: T)      = Append(xs, x)
}
```

Pico needs a way to declare C functions and to mark names that other files may use. Add two cases to `Item`:

```ling
Extern = "extern" "fn" name:Name "(" params:Param,* ")" "->" result:Type ";"
       => Extern(name, params, result: result)
Public = "pub" item:Item                                     => Export(item)
```

`lib/math.pico`:

```rust
pub extern fn sqrt(x: Float) -> Float;
pub extern fn sin(x: Float) -> Float;

pub fn largest(xs: [Float]) -> Option<Float> {
  if length(xs) == 0 { return None; }
  let mut best = xs[0];
  for x in xs { if x > best { best = x; } }
  Some(best)
}
```

`lib/prelude.pico`:

```rust
pub fn map<A, B>(xs: [A], f: fn(A) -> B) -> [B] {
  let mut out = [];
  for x in xs { push(out, f(x)); }
  out
}

pub fn filter<A>(xs: [A], keep: fn(A) -> Bool) -> [A] {
  let mut out = [];
  for x in xs { if keep(x) { push(out, x); } }
  out
}
```

Generic functions are compiled separately for each type they are used with, so `map` over floats is as fast as a loop written by hand.

## Part 6: Errors as values

`Result<T, E>`, `Ok`, `Err` and `Propagate` are all in place. This works already:

```rust
fn parse_age(text: Text) -> Result<Int, Text> {
  let n = parse_int(text)?;
  if n < 0 { return Err("an age cannot be negative"); }
  Ok(n)
}
```

Using `?` in a function that does not return a `Result` is reported by Core.

## Part 7: Something new

Pico gets a construct for trying things again: `retry 3 { download(url) }` runs a block until it gives `Ok`, at most three times, and gives the last result.

```ling
rule Expr {
  Retry = "retry" times:Expr body:Block                      => Retry(times, body)
}

construct Retry(times: Node, body: Node) {
  type {
    check(times, i64)
    let t = infer(body)
    if not (t is AppliedType(TypeName("Result"), _)) {
      fail "`retry` needs a block that gives a Result, but this gives {t}" at body
        help "wrap the last value in Ok(…)"
    }
    if constant(times) is some(n) and n < 1 {
      fail "`retry` must try at least once" at times
    }
    t
  }
  lower {
    let left   = fresh("left")
    let result = fresh("result")
    Block([
      Let(left, times),
      Let(result, body),
      While(And(Gt(Var(left), IntLit(1)), Not(TypeTest(Var(result), variant("Ok")))), Seq([
        Update(Var(left), Sub, IntLit(1)),
        Assign(Var(result), body.copy()),
      ])),
    ], Var(result))
  }
}
```

(In your file, add `Retry` to the existing `Expr`, or write `extend rule Expr { … }` in `extras.ling`.)

Read the construct from top to bottom. `type` says what is allowed and gives a clear message if it is not. `lower` builds what you would have written by hand: a counter, a first try, and a loop. `variant("Ok")` is the type of one variant.

## Part 8: Checks

`extras.ling`:

```ling
check ignored_result(s: Stmt.Do) {
  if type_of(s.value) is AppliedType(TypeName("Result"), _) {
    warn "this may fail, and the error is ignored" at s.value
      help "add `?` to pass the error on, or use `match`"
  }
}

check type_names(s: Struct) {
  let first = s.name.text.chars()[0]
  if first != first.upper() {
    warn "names of types start with a capital" at s.name
      fix s.name with first.upper() + s.name.text.chars()[1..].join("")
  }
}
```

## Part 9: Optimizations

`map(map(xs, f), g)` creates a list only to throw it away. You know that, because you wrote `map`:

```ling
optimize lists {
  stage: early

  `map(map($xs, $f), $g)`          => `map($xs, |x| $g($f(x)))`                     when pure(f) and pure(g)
  `filter(filter($xs, $p), $q)`    => `filter($xs, |x| $p(x) && $q(x))`             when pure(p) and pure(q)
  `length(map($xs, $f))`           => `length($xs)`                                 when pure(f)
}
```

`stage: early` applies the rules while the calls are still visible. The condition is needed because joining two `map`s changes the order in which `f` and `g` run, which matters if they print something.

```console
$ ling trace tour.pico
tour.pico:17:12  lists rule 1  map(map([1, 2, 3], double), |x| x + 1)  =>  map([1, 2, 3], |x| (|x| x + 1)(double(x)))
tour.pico:19:9   lists rule 3  length(map(xs, double))                 =>  length(xs)
```

## Part 10: Tests

```ling
test "structs and methods" {
  run `
    struct Point { x: Int, y: Int }
    impl Point { fn sum(self) -> Int { self.x + self.y } }
    fn main() { print(Point { x: 3, y: 4 }.sum()); }
  ` prints "7"
}

test "match must be complete" {
  reject `
    enum Light { Red, Green }
    fn go(l: Light) -> Bool { match l { Green => true } }
    fn main() { }
  ` with "missing: Red"
}

test "retry" {
  reject `fn main() { retry 3 { 5 }; }` with "needs a block that gives a Result"
}

test "maps are joined" {
  optimize Expr`map(map(a, f), g)` into Expr`map(a, |x| g(f(x)))`
}

test files "tests/*.pico"
```

For each program, put the expected output next to it, in `shapes.out`, or let Ling write it:

```console
$ ling test --update
```

The finished language is in [`examples/pico`](../../examples/pico).

## Where to go from here

| You want | Read |
|---|---|
| interfaces or traits | [types](../reference/types.md#interfaces-traits-and-type-classes) |
| ownership instead of garbage collection | [memory](../reference/behavior.md#owned) |
| async functions | [concurrency](../reference/behavior.md#concurrency) |
| macros | [macros](../reference/macros.md#pattern-macros) |
| short recipes for single features | [cookbook](cookbook.md) |
| to see how large languages are done | [language guides](../languages/README.md) |
