# Guide: JavaScript

> This guide shows how the language fits the design. It is ahead of the implementation; see [how far this version gets](../status.md#what-that-means-for-the-language-guides).

JavaScript is small at its core, with many special cases around it. The parser needs optional semicolons and two readings of `/`. The rest is a dynamic language with prototypes.

## Settings

```ling
language Jesse {
  files: "*.js", "*.mjs"
}

layout {
  style: semicolons
  never_split: "return", "break", "continue", "throw", "yield", "async"
}

names {
  scope: block
  unknown: runtime
  redeclare: forbid
}

types {
  mode: dynamic
  literal integer: f64
  literal decimal: f64
}

behavior {
  memory: gc
  errors: exceptions { base: any }          // `throw 5` is allowed
  objects: prototypes
  truthiness: javascript
  equality: loose_equal
  concurrency: event_loop
  strings: utf16
}

modules { style: files, extensions: ".js", ".mjs", index: "index.js", find: find_module }
```

All numbers are `f64`, as the language requires. Ling keeps a number in an integer register when it can show that the result is the same, for example for loop counters.

`find_module` is on the [modules page](../reference/modules.md#imports).

## Tokens

```ling
token Regex  = "/" body:(RegexChar | RegexClass)+ "/" flags:letter*     as regex(body, flags)
token RegexChar  = ("\\" any) | (any except "/" | "\\" | "[" | newline)
token RegexClass = "[" (("\\" any) | (any except "]" | "\\" | newline))* "]"
token Name   = ("$" | "_" | ident_start) ("$" | ident_continue)*
token BigInt = digits:digit+ "n"                                        as int(digits)
skip space
skip newline
skip "//" until newline
skip "/*" until "*/" "*/"
```

There is no code that decides between `/` as division and `/` as the start of a regular expression. The lexer only tries `Regex` where the grammar allows an `Expr`.

Templates are a [tight rule](../reference/grammar.md#tight-rules):

```ling
tight rule Template = "`" parts:TemplatePart* "`"                       => Interpolate(parts)
tight rule TemplatePart {
  Hole = "${" value:Expr "}"                                            => value
  Text = text:TemplateText                                              => TextLit(text)
}
token TemplateText = (("\\" any) | ("$" !"{") | (any except "`" | "$" | "\\"))+    as text(escapes: javascript)
```

Because programs contain backticks and `$`, quotes in this definition use double backticks, and `$$` for a dollar sign.

## Variables

```ling
rule Stmt {
  Var   = "var" items:VarItem,+ ";"       => Seq(items.map(i => Let(i.name, i.value, scope: function, hoist: true)))
  Let   = "let" items:VarItem,+ ";"       => Seq(items.map(i => Let(i.name, i.value)))
  Const = "const" items:VarItem,+ ";"     => Seq(items.map(i => Const(i.name, i.value)))
  Fn    = async:"async"? "function" star:"*"? name:Name "(" params:Param,* ")" body:Block
        => Function(name, params, body, async: async, generator: star)
}
```

`hoist: true` makes a `var` readable, as `undefined`, before its line. Reading a `let` too early throws `ReferenceError`; Core does this for variables that are declared later in the same scope, and leaves the test out where it can see that it is not needed.

## Objects

```ling
rule Expr {
  Object = "{" fields:list(Property, ",", trailing: allow) "}"          => ObjectLit(fields)
  Array  = "[" items:list(ArrayItem, ",", trailing: allow) "]"          => ListLit(items)
  Get    = object:Expr "." name:Name                                    => Get(object, name)
  Index  = object:Expr "[" index:Expr "]"                               => Index(object, index)
  Safe   = object:Expr "?." name:Name                                   => GetSafe(object, name)
  New    = "new" type:Expr ("(" args:Arg,* ")")?                        => New(type, args)
  Class  = "class" name:Name? ("extends" parent:Expr)? "{" members:ClassMember* "}"
         => Class(name, members, parents: [parent])
}
rule Property {
  Short  = name:Name                                                    => FieldInit(name, Var(name))
  Pair   = name:(Name | String) ":" value:Expr                          => FieldInit(name, value)
  Calc   = "[" key:Expr "]" ":" value:Expr                              => FieldInit(key, value)
  Method = name:Name "(" params:Param,* ")" body:Block                  => FieldInit(name, Lambda(params, body, this: caller))
  Getter = soft "get" name:Name "(" ")" body:Block                      => Property(name, get: body)
  Spread = "..." value:Expr                                             => Spread(value)
}
```

With `objects: prototypes`, classes are functions with a prototype, as the language defines them. Objects made in the same way share a hidden shape, so `point.x` is normally one comparison and one memory read.

A statement cannot start with an object, and an arrow function's body in braces is a block:

```ling
rule Stmt {
  Do     = value:(Expr without Expr.Object, Expr.Class, Expr.Function) ";"
}
```

This restriction ends inside brackets, so `({}).toString()` works.

## `this` and arrow functions

```ling
rule Expr {
  This     = "this"                                                     => Self()
  Function = "function" name:Name? "(" params:Param,* ")" body:Block    => Lambda(params, body, this: caller)
  Arrow1   = param:Name "=>" body:ArrowBody when same_line()            => Lambda([Param(param)], body)
  ArrowN   = "(" params:Param,* ")" "=>" body:ArrowBody                 => Lambda(params, body)
}
rule ArrowBody {
  prefer Block = body:Block
  Value        = value:Expr
}
```

`this: caller` means that `this` is whatever the function is called on. Without it, `this` is captured from outside like any other variable.

`(a, b) => a + b` begins like the bracketed expression `(a, b)`. Ling follows both readings until it sees the `=>`.

## Equality

`===` is `Same`-like for objects and compares values for the rest; `==` first converts:

```ling
rule Expr {
  operators {
    left "===" => strict_equal, "!==" => (a, b) => Not(strict_equal(a, b)), "==", "!="
  }
}
fn strict_equal(a: Node, b: Node) -> Node = Core.Eq(a, b)
fn loose_equal(a: Node, b: Node) -> Node =
  if type_of(a) == type_of(b) and type_of(a) != any { Core.Eq(a, b) }
  else { Call(Var("%looseEquals"), [a, b]) }
```

`%looseEquals` follows the table in the specification and is written in JavaScript in the prelude. Names starting with `%` cannot be typed in a program, so they cannot clash.

## Async code and generators

```ling
rule Expr {
  Await = soft "await" value:Expr when directly_inside(Async)           => Await(value)
  Yield = "yield" value:Expr?                                           => Yield(value)
}
rule Stmt {
  ForOf    = "for" "(" kind:DeclWord name:Binding "of" source:Expr ")" body:Stmt  => ForEach(name, source, body)
  ForIn    = "for" "(" kind:DeclWord name:Binding "in" source:Expr ")" body:Stmt
           => ForEach(name, Call(Var("%keysInOrder"), [source]), body)
}
```

`Async` here stands for the rule that wraps the body of async functions. The event loop runs promise callbacks before timers, as the specification requires, with `event_loop { microtasks: true }`.

A `let` in a `for` header is a new variable in each round, which matters for closures: `Let(…, per_iteration: true)`.

## An optimization

```ling
optimize arrays {
  stage: early
  ``$xs.filter($p).length``          => ``$xs.reduce((n, x) => $p(x) ? n + 1 : n, 0)``   when pure(p) and is_array(xs)
  ``$xs.filter($p)[0]``              => ``$xs.find($p)``                                 when pure(p) and is_array(xs)
  ``Object.keys($o).length === 0``   => ``%isEmpty($o)``
}
fn is_array(x: Node) -> bool = type_of(x) is ListType(_)
```

The conditions matter: any object can have its own method called `filter`.

## What is left

| Not covered | Comment |
|---|---|
| speed comparable to V8 | hot functions are compiled again for the types they see, but decades of work are not matched |
| the built-in library | `Array`, `Date`, `Intl`, `Promise` …; large, though most can be written in JavaScript |
| browser and Node.js functions | separate projects |
| `with` and old-style `eval` | they make every name dynamic; possible with `unknown: runtime`, at a high cost |
| regular expressions | lookbehind and named groups are in `std.runtime.regex`; the `v` flag is not |

**See also:** [TypeScript](typescript.md) · [Layout](../reference/layout.md#semicolons-optional-semicolons)
