# Macros and compile-time code reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

This page is about languages whose *programs* can generate code: macros, preprocessors, templates and constant evaluation. If you only want shorthand syntax in your own language, a [quote](meanings.md#3-write-it-in-your-own-language) is enough.

| Feature | Known from | Section |
|---|---|---|
| Text-level macros and includes | C, C++ | [Preprocessors](#preprocessors) |
| Pattern macros | Rust `macro_rules!`, Scheme | [Pattern macros](#pattern-macros) |
| Macros written as functions | Rust procedural macros, Lisp | [Function macros](#function-macros) |
| Functions that run while compiling | `constexpr`, `const fn`, Zig `comptime` | [Compile-time evaluation](#compile-time-evaluation) |
| Templates | C++ | [Templates](#templates-and-specialisation) |

## Preprocessors

The C preprocessor is included:

```ling
use std.c.preprocessor

preprocessor {
  include_paths: "/usr/include", "include"
  define: map { "__TINYC__": "1" }
}
```

It supports `#include`, `#define` with parameters, `#` and `##`, variadic macros, `#if` and friends, `#pragma`, `#line`, and the standard predefined macros. Messages show both the macro and the place where it was used:

```text
Error: cannot add int and char *
   ╭─[main.c:5:11]
 5 │   int x = TWICE(name);
   │           ─────┬─────
   │                ╰── in this use of the macro `TWICE`
   ├─[main.c:1:18]
 1 │ #define TWICE(a) ((a) + (a))
   │                  ─────┬─────
   │                       ╰── here, `a` is `name`
───╯
```

Write your own as a function from tokens to tokens:

```ling
// `@version` becomes a text with the version number
preprocess versions(tokens: list<Token>) -> list<Token> {
  tokens.map(t => if t.text == "@version" { Token.text("1.4.2", at: t) } else { t })
}
```

Preprocessors run in the order they are declared, before parsing.

## Pattern macros

```ling
rule Item {
  Macro = "macro" name:Name "{" arms:MacroArmDecl+ "}"          => MacroRules(name, arms)
}
rule MacroArmDecl = "(" pattern:balanced ")" "=>" "{" template:balanced "}" ";"
                  => MacroArm(pattern, template)

rule Expr {
  UseMacro = name:Name ~ "!" "(" tokens:balanced ")"            => MacroCall(name, tokens)
}
```

This gives programs macros like these:

```rust
macro maximum {
  ($x:Expr) => { $x };
  ($x:Expr, $($rest:Expr),+) => {
    { let a = $x; let b = maximum!($($rest),+); if a > b { a } else { b } }
  };
}

print maximum!(3, 9, 4);
```

`balanced` matches any tokens as long as brackets come in pairs. Inside a macro pattern:

| Write | Matches |
|---|---|
| `$x:Expr` | anything the grammar rule `Expr` matches; every rule and token of your grammar can be used |
| `$( … ),*` | repetition with a separator; also `+` and `?` |
| anything else | exactly those tokens |

After expansion, the result is parsed with the rule that fits the place of the call, so macros can be used wherever you add a `MacroCall` case: expressions, statements, items, patterns or types.

Settings:

```ling
macros {
  hygiene: locals          // full, locals (Rust), or none (C)
  max_depth: 128
  order: textual           // textual: usable below the declaration. anywhere: everywhere in the module
  fragments: map { "expr": Expr, "ident": Name }   // other names for rules, for use after `$x:`
}
```

With `hygiene: locals`, variables made by a macro cannot clash with the program's variables.

## Function macros

A macro can also be a function in the programmer's own language that runs while compiling. It receives and returns syntax:

```ling
rule Item {
  MacroFn = "macro" "fn" name:Name "(" params:Param,* ")" body:Block
          => Function(name, params, body, const: true, attributes: [Attribute("macro")])
}
rule Expr {
  Quote  = "quote" "{" code:balanced "}"             => QuoteCode(code)
  Splice = "$" "{" value:Expr "}"                    => SpliceCode(value)
}
use std.macros.code                                  // QuoteCode, SpliceCode and the type `Code`
```

```rust
macro fn logged(code) {
  return quote { print "start"; ${code}; print "done"; };
}
```

Attributes that change a declaration (`#[derive(Debug)]`, `@dataclass`) are connected to a macro or to a helper function:

```ling
rule Item {
  WithAttribute = "@" name:Name item:Item            => Decorate(name, item)
}

construct Decorate(name: Name, item: Node) {
  lower {
    match name.text {
      "dataclass" => add_constructor(item)
      _           => fail "there is no `@{name}`" at name
    }
  }
}

fn add_constructor(item: Node) -> Node {
  let c = if item is Class { item } else { fail "`@dataclass` needs a class" at item }
  let params = c.fields.map(f => Param(f.name, type: f.type))
  let body   = Seq(c.fields.map(f => Assign(Get(Self(), f.name), Var(f.name))))
  c.with(members: c.members + [Constructor(params, body)])
}
```

## Compile-time evaluation

Ling can run any Core code while compiling. Mark functions that allow it, and places that need it:

```ling
rule Item {
  Fn     = const:"const"? "fn" name:Name "(" params:Param,* ")" body:Block
         => Function(name, params, body, const: const)
  Const  = "const" name:Name "=" value:Expr ";"         => Const(name, StaticEval(value))
  Assert = "static_assert" "(" cond:Expr ")" ";"        => StaticAssert(cond)
}
rule Type {
  Array  = "[" item:Type ";" size:Expr "]"              => ArrayType(item, StaticEval(size))
}
rule Stmt {
  If     = "if" "const" cond:Expr then:Block ("else" otherwise:Block)?
         => StaticIf(cond, then, otherwise)
}
```

```rust
const fn square(n) { return n * n; }
const SIZE = square(8);
let board: [Int; SIZE] = empty();
```

- Mistakes such as overflow or a bad index are compile errors that show the calls that led there.
- Code that reads input, or calls an `extern` function, cannot run at compile time and is reported.
- With `StaticIf`, the branch that is not used is not checked for types. That makes it possible to write code for different systems.
- Evaluation stops after a number of steps; `behavior { static_steps: 10_000_000 }` changes the limit.

## Templates and specialisation

Templates are [generics](types.md#generics) that are checked again for every use:

```ling
types {
  generics: templates
}

rule Item {
  Template = "template" "<" params:TemplateParam,* ">" item:Item     => item.with(type_params: params)
  Full     = "template" "<" ">" "struct" name:Name "<" args:Type,+ ">" "{" members:Member* "}" ";"
           => Specialize(name, args, members)
}
rule TemplateParam {
  Type  = ("typename" | "class") name:Name ("=" default:Type)?       => TypeParam(name, default: default)
  Value = type:Type name:Name ("=" default:Expr)?                    => ConstParam(name, type, default: default)
}
```

- The most specific `Specialize` that fits is used. If two fit equally well, that is an error that shows both.
- A template that cannot be filled in for certain types is not a candidate for overloading (known as SFINAE), because [overload resolution](names.md#overloading) uses `attempt`.
- Messages about a template show the chain of uses, shortest first.

**Next:** [Modules](modules.md)
