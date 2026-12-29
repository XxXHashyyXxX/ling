# Cookbook

Short answers to "how do I add…?". Each recipe is complete, and assumes rules named `Stmt`, `Expr`, `Block` and `Type` as in the [first tutorial](first-language.md).

**Syntax:** [no semicolons](#no-semicolons) · [indentation](#blocks-by-indentation) · [text with values inside](#text-with-values-inside) · [comments](#comments) · [numbers with units](#numbers-with-units) · [calls without brackets](#calls-without-brackets) · [pipes](#pipes)
**Statements:** [for loops](#three-kinds-of-for) · [switch](#switch) · [several values](#assigning-several-values) · [with](#closing-things-automatically)
**Expressions:** [if as a value](#if-as-a-value) · [lambdas](#short-functions) · [comprehensions](#list-comprehensions) · [optional chaining](#optional-chaining) · [named arguments](#named-and-default-arguments)
**Types:** [annotations](#optional-type-annotations) · [classes](#classes) · [interfaces](#interfaces) · [operators](#operators-on-your-own-types) · [generics](#generic-functions)
**Behavior:** [exceptions](#exceptions) · [generators](#generators) · [async](#async-and-await) · [big numbers](#whole-numbers-without-a-limit) · [C functions](#calling-a-c-function)
**Whole languages:** [calculator](#a-calculator) · [configuration files](#a-configuration-file-format) · [Brainfuck](#brainfuck) · [Lisp](#a-small-lisp) · [stack language](#a-stack-language)

## Syntax

### No semicolons

```ling
layout {
  style: lines
}
rule Stmt {
  Let   = "let" name:Name "=" value:Expr end       => Let(name, value)
  Print = "print" value:Expr end                   => Print(value)
}
```

### Blocks by indentation

```ling
layout {
  style: indent
}
rule Stmt {
  If   = "if" cond:Expr ":" then:Suite ("else" ":" otherwise:Suite)?   => If(cond, then, otherwise)
}
rule Suite = body:indented(Stmt)                   => Block(body)
```

### Text with values inside

`"Hello {name}, you are {age + 1}"`:

```ling
rule Expr {
  Template = parts:Template
}
tight rule Template = "\"" parts:TemplatePart* "\""     => Interpolate(parts)
tight rule TemplatePart {
  Hole = "{" value:Expr "}"                             => value
  Text = text:TemplateText                              => TextLit(text)
}
token TemplateText = (("\\" any) | (any except "\"" | "{"))+     as text(escapes: c)
```

Remove any case that uses the `String` token, or the two will compete.

### Comments

```ling
skip space
skip newline
skip "--" until newline
skip nested "{-" "-}"
```

The first `skip` replaces the defaults, so spaces and line breaks must be listed.

### Numbers with units

`5s`, `200ms`:

```ling
rule Expr {
  Duration = value:Integer ~ unit:("ms" | "s" | "min")
           => IntLit(value * milliseconds(unit))
}
fn milliseconds(unit: text) -> int {
  match unit { "ms" => 1, "s" => 1000, "min" => 60_000, _ => fail "unknown unit {unit}" }
}
```

The calculation happens while compiling. For units that are checked as types, see [your own kind of type](../reference/types.md#your-own-kind-of-type).

### Calls without brackets

`max 3 4`, as in Haskell and OCaml:

```ling
rule Expr {
  Apply = callee:Expr arg:Expr                     => Call(callee, [arg])
  operators {
    left "+", "-"
    left "*", "/"
    left Apply
  }
}
types {
  curry: true            // `max 3` is a function that waits for the second argument
}
```

Calls with all arguments are compiled as normal calls. *(Planned:)* `curry` does not work yet; without it, `max 3 4` calls the result of `max 3`.

### Pipes

`names |> filter(short) |> map(upper)`: the value on the left becomes the first argument.

```ling
rule Expr {
  operators {
    left "|>" => pipe
  }
}
fn pipe(value: Node, step: Node) -> Node {
  match step {
    Call(f, args) => Call(f, [value] + args)
    f             => Call(f, [value])
  }
}
```

## Statements

### Three kinds of `for`

```ling
rule Stmt {
  // for x in xs { }
  ForIn    = "for" name:Name "in" source:Expr body:Block
           => ForEach(name, source, body)
  // for i = 1 to 10 step 2 { }
  ForCount = "for" name:Name "=" from:Expr "to" to:Expr ("step" step:Expr)? body:Block
           => ForEach(name, Range(from, to, inclusive: true, step: step), body)
  // for (i = 0; i < 10; i += 1) { }
  ForC     = "for" "(" init:Stmt cond:Expr ";" step:Expr ")" body:Block
           => Block([init, While(cond, body, step: step)])
}
```

### Switch

Without falling through:

```ling
rule Stmt {
  Switch = "switch" value:Expr "{" cases:SwitchCase* "}"      => Switch(value, cases)
}
rule SwitchCase {
  Case = "case" values:Expr,+ ":" body:Stmt*                  => Case(values, Seq(body))
  Else = "default" ":" body:Stmt*                             => Default(Seq(body))
}
```

### Assigning several values

`a, b = b, a`:

```ling
rule Stmt {
  SetMany = targets:list(Expr, ",", min: 2) "=" values:list(Expr, ",", min: 2) ";"
          => AssignMany(targets, values)
}
construct AssignMany(targets: list<Node>, values: list<Node>) {
  lower {
    if targets.length != values.length {
      fail "{targets.length} variables, but {values.length} values" at targets[0]
    }
    let saved = values.map(v => once(v))
    Seq(targets.zip(saved).map((t, v) => Assign(t, v)))
  }
}
```

All values are calculated before the first assignment, so swapping works.

### Closing things automatically

*Planned; this does not work yet.* `Defer` does.

```ling
rule Stmt {
  With  = "with" value:Expr "as" name:Name body:Block         => With(value, body, name: name)
  Defer = "defer" body:Stmt                                   => Defer(body)
}
types {
  interfaces { closeable: "Close" }        // `With` calls `close` from this interface
}
```

## Expressions

### If as a value

`If` is a value when both branches are. Allow it in `Expr`:

```ling
rule Expr {
  If     = "if" cond:Expr "then" yes:Expr "else" no:Expr      => If(cond, yes, no)
  Choose = cond:Expr "?" yes:Expr ":" no:Expr                 => If(cond, yes, no)
  operators {
    right Choose
    left  "+", "-"
  }
}
```

### Short functions

```ling
rule Expr {
  Lambda1 = param:Name "=>" body:Expr                         => Lambda([Param(param)], body)
  LambdaN = "(" params:Param,* ")" "=>" body:(Block | Expr)   => Lambda(params, body)
}
```

Variables around the function are captured automatically.

### List comprehensions

`[x * x for x in xs if x > 0]`: see the full construct in [declaring names](../reference/meanings.md#scope-declaring-names).

### Optional chaining

```ling
rule Expr {
  Get     = object:Expr "." name:Name                         => Get(object, name)
  GetSafe = object:Expr "?." name:Name                        => GetSafe(object, name)
  operators {
    right "??" => Coalesce
  }
}
```

### Named and default arguments

```ling
rule Param = name:Name ("=" default:Expr)?                    => Param(name, default: default)
rule Arg {
  Named = name:Name ":" value:Expr                            => NamedArg(name, value)
  Plain = value:Expr
}
rule Expr {
  Call = callee:Expr "(" args:Arg,* ")"                       => Call(callee, args)
}
```

## Types

### Optional type annotations

```ling
rule Stmt {
  Let = "let" name:Name (":" type:Type)? "=" value:Expr ";"   => Let(name, value, type: type)
}
rule Type {
  Named = name:Name                                           => TypeName(name)
  List  = "[" item:Type "]"                                   => ListType(item)
}
```

### Classes

```ling
rule Stmt {
  Class = "class" name:Name ("extends" parent:Type)? "{" members:Member* "}"
        => Class(name, members, parents: [parent])
}
rule Member {
  Field  = name:Name (":" type:Type)? ("=" value:Expr)? ";"   => Field(name, type, default: value)
  Init   = "init" "(" params:Param,* ")" body:Block           => Constructor(params, body)
  Method = "fn" name:Name "(" params:Param,* ")" body:Block   => Method(name, params, body)
}
rule Expr {
  New    = "new" type:Type "(" args:Expr,* ")"                => New(type, args)
  This   = "this"                                             => Self()
  Super  = "super"                                            => Super()
  Get    = object:Expr "." name:Name                          => Get(object, name)
}
```

`none` in a list is ignored, so `parents: [parent]` is right with and without `extends`.

### Interfaces

```ling
rule Stmt {
  Interface = "interface" name:Name "{" members:Signature* "}"          => Interface(name, members)
  Implement = "implement" what:Type "for" type:Type "{" members:Member* "}"
            => Implement(what, type, members)
}
rule Signature = "fn" name:Name "(" params:Param,* ")" ("->" result:Type)? ";"
               => Method(name, params, none, result: result)
```

### Operators on your own types

```ling
types {
  operators {
    Add: "plus"
    Eq: "equals"
    Index: "at"
  }
}
```

`a + b` calls `a.plus(b)` if `a` is not a built-in type.

### Generic functions

```ling
rule Stmt {
  Fn = "fn" name:Name ("<" generics:Generic,+ ">")? "(" params:Param,* ")" body:Block
     => Function(name, params, body, type_params: generics)
}
rule Generic = name:Name (":" bound:Type)?                    => TypeParam(name, bounds: [bound])
```

In `inferred` mode, functions without annotations are generic automatically.

## Behavior

### Exceptions

```ling
behavior {
  errors: exceptions
}
rule Stmt {
  Try   = "try" body:Block "catch" name:Name handler:Block    => Try(body, [Catch(handler, name: name)])
  Throw = "throw" value:Expr ";"                              => Throw(value)
}
```

### Generators

*Planned; this does not work yet.*

```ling
rule Stmt {
  Fn    = "fn" generator:"*"? name:Name "(" params:Param,* ")" body:Block
        => Function(name, params, body, generator: generator)
  Yield = "yield" value:Expr ";"                              => Yield(value)
}
```

```text
fn* count(n) { let i = 0; while i < n { yield i; i = i + 1; } }
for x in count(3) { print x; }
```

### Async and await

*Planned; this does not work yet.*

```ling
behavior {
  concurrency: event_loop
}
rule Stmt {
  Fn = async:"async"? "fn" name:Name "(" params:Param,* ")" body:Block
     => Function(name, params, body, async: async)
}
rule Expr {
  Await = "await" value:Expr                                  => Await(value)
}
library {
  include std.runtime.tasks
}
```

### Whole numbers without a limit

*Planned; this does not work yet.*

```ling
behavior {
  overflow: grow
}
```

Small numbers stay in registers. A number is only moved to the heap when it no longer fits.

### Calling a C function

```ling
library {
  extern fn cos(x: Float) -> Float
  extern fn crc32(start: c_ulong, data: ptr<u8>, size: c_uint) -> c_ulong from "z"
}
```

## Whole languages

### A calculator

```ling
language Calc

rule Program = Line*
rule Line    = value:Expr ";"                                 => Print(value)
rule Expr {
  Int   = value:Integer                                       => FloatLit(value)
  Real  = value:Decimal                                       => FloatLit(value)
  Group = "(" inner:Expr ")"                                  => inner
  operators {
    left "+", "-"
    left "*", "/"
    prefix "-"
    right "^" => Pow
  }
}
```

### A configuration file format

A Ling language does not have to be a programming language. This one checks a configuration file and prints it as JSON:

```ling
language Conf

layout {
  style: lines
}
skip space
skip "#" until newline

rule File    = sections:Section*                              => Print(TextLit("\{" + json(sections) + "\}"))
rule Section = "[" name:Name "]" end entries:Entry*
rule Entry   = key:Name "=" value:Value end
rule Value {
  Number = value:Integer
  Text   = value:String
  Yes    = "yes"
  No     = "no"
}

fn json(sections: list<Node>) -> text =
  sections.map(s => "\"{s.name}\": \{" + s.entries.map(e => "\"{e.key}\": {show(e.value)}").join(", ") + "\}").join(", ")

fn show(v: Node) -> text = match v {
  Value.Number => "{v.value}"
  Value.Text   => "\"{v.value}\""
  Value.Yes    => "true"
  Value.No     => "false"
}

check no_duplicates(s: Section) {
  for (a, b) in s.entries.sort_by(e => e.key.text).pairs() {
    if a.key == b.key { fail "`{b.key}` is set twice" at b.key note "first here" at a.key }
  }
}
```

### Brainfuck

```ling
language Brainfuck {
  files: "*.bf"
}

skip any except "+" | "-" | "<" | ">" | "." | "," | "[" | "]"

rule Program = code:Op*                                       => Block([setup()] + code)
rule Op {
  Right = ">"                                                 => Update(pointer(), Add, IntLit(1))
  Left  = "<"                                                 => Update(pointer(), Sub, IntLit(1))
  Up    = "+"                                                 => Assign(cell(), Add(cell(), IntLit(1, type: u8), overflow: wrap))
  Down  = "-"                                                 => Assign(cell(), Sub(cell(), IntLit(1, type: u8), overflow: wrap))
  Out   = "."                                                 => Call(Var("putchar"), [cell()])
  In    = ","                                                 => Assign(cell(), Call(Var("getchar"), []))
  Loop  = "[" body:Op* "]"                                    => While(Ne(cell(), IntLit(0, type: u8)), Block(body))
}

fn setup() -> Node = Seq([
  global("tape", ArrayType(TypeName("Byte"), 30_000)),
  global("p", TypeName("Int")),
])
fn global(id: text, type: Type) -> Node = Let(name(id), type: type, scope: module)
fn pointer() -> Node = Var("p")
fn cell() -> Node    = Index(Var("tape"), Var("p"))

types {
  type Byte = u8
  type Int  = i64
}
behavior {
  uninitialized: zero
}
library {
  extern fn putchar(c: u8) -> c_int
  fn getchar() -> u8 = Cast(Call(Var("read_byte"), []), u8)
  extern fn read_byte() -> c_int = "getchar"
}

optimize loops {
  // [-] sets a cell to zero
  `[-]` => Assign(cell(), IntLit(0, type: u8))
}
```

LLVM joins `+++` into one addition by itself. The loop `[-]` is a typical example of something only you know.

### A small Lisp

```ling
language MiniLisp {
  files: "*.lisp"
}

skip space
skip newline
skip ";" until newline

token Symbol = (letter | "+" | "-" | "*" | "/" | "<" | ">" | "=" | "?" | "!") (letter | digit | "-" | "+" | "*" | "/" | "<" | ">" | "=" | "?" | "!")*

rule Program = Form*
rule Form {
  Define = "(" "define" name:Symbol value:Expr ")"            => Let(name, value)
  Func   = "(" "define" "(" name:Symbol params:Param* ")" body:Expr+ ")"
         => Function(name, params, Block(body))
  Show   = value:Expr                                         => Print(value)
}
rule Param = name:Symbol                                      => Param(name)

rule Expr {
  Int    = value:Integer                                      => IntLit(value)
  Text   = value:String                                       => TextLit(value)
  Var    = name:Symbol                                        => Var(name)
  If     = "(" "if" cond:Expr yes:Expr no:Expr ")"            => If(cond, yes, no)
  Lambda = "(" "lambda" "(" params:Param* ")" body:Expr+ ")"  => Lambda(params, Block(body))
  Let    = "(" "let" "(" vars:Binding* ")" body:Expr+ ")"     => Block(vars + body)
  Apply  = "(" callee:Expr args:Expr* ")"                     => apply(callee, args)
}
rule Binding = "(" name:Symbol value:Expr ")"                 => Let(name, value)

fn apply(callee: Node, args: list<Node>) -> Node {
  match callee {
    Var("+") => args.fold(IntLit(0), (a, b) => Add(a, b))
    Var("*") => args.fold(IntLit(1), (a, b) => Mul(a, b))
    Var("-") => if args.length == 1 { Neg(args[0]) } else { args[1..].fold(args[0], (a, b) => Sub(a, b)) }
    Var("<") => Lt(args[0], args[1])
    Var("=") => Eq(args[0], args[1])
    _        => Call(callee, args)
  }
}

behavior {
  tail_calls: always
}
types {
  mode: dynamic
}
```

```lisp
(define (fact n) (if (< n 2) 1 (* n (fact (- n 1)))))
(fact 10)
```

### A stack language

In a language like Forth, `2 3 + .` prints 5. The stack can disappear while compiling, by keeping a list of nodes:

```ling
language Stacky

rule Program = words:Word*                                    => run(words)
rule Word {
  Number = value:Integer
  Plus   = "+"
  Times  = "*"
  Dup    = "dup"
  Swap   = "swap"
  Show   = "."
}

fn run(words: list<Node>) -> Node {
  var stack = []
  var code  = []
  for w in words {
    let needed = match w { Word.Number => 0, Word.Dup => 1, Word.Show => 1, _ => 2 }
    if stack.length < needed {
      fail "`{w.source}` needs {needed} values, but the stack has {stack.length}" at w
    }
    match w {
      Word.Number => stack.push(IntLit(w.value))
      Word.Plus   => { let b = stack.pop(); let a = stack.pop(); stack.push(Add(a, b)) }
      Word.Times  => { let b = stack.pop(); let a = stack.pop(); stack.push(Mul(a, b)) }
      Word.Dup    => { let v = fresh("v"); code.push(Let(v, stack.pop())); stack.push(Var(v)); stack.push(Var(v)) }
      Word.Swap   => { let b = stack.pop(); let a = stack.pop(); stack.push(b); stack.push(a) }
      Word.Show   => code.push(Print(stack.pop()))
    }
  }
  Seq(code)
}
```

Finding an empty stack while compiling comes for free.
