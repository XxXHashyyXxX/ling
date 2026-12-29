# Language files reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

A language definition is one or more `.ling` files. This page covers their overall structure.

## The header

Every definition starts with a name:

```ling
language Tiny
```

Settings can be added:

```ling
language Tiny {
  files: "*.tiny"                 // default: the name in small letters
  version: "0.3.0"
  command: "tiny"                 // the name of the compiler you build
  keywords: exact                 // or any_case
  description: "A small language for learning"
}
```

## What can be in a file

| Declaration | For | Page |
|---|---|---|
| `rule`, `token`, `skip`, `reserve`, `recover` | syntax | [Grammar](grammar.md) |
| `layout` | line breaks and indentation | [Layout](layout.md) |
| `construct` | new building blocks | [Meanings](meanings.md#writing-your-own-construct) |
| `names` | scopes and lookup | [Names](names.md) |
| `types`, `typeform` | types | [Types](types.md) |
| `behavior` | memory, errors, numbers, threads | [Behavior](behavior.md) |
| `optimize`, `pass`, `pipeline` | speed | [Optimizations](optimizations.md) |
| `check`, `checks`, `analysis` | finding mistakes | [Checks](checks.md) |
| `messages`, `explain`, `diagnostics` | how mistakes are explained | [Diagnostics](diagnostics.md) |
| `macros`, `preprocess`, `preprocessor` | programs that generate code | [Macros](macros.md) |
| `modules`, `library` | several files, standard library | [Modules](modules.md) |
| `target` | processor and output | [Backend](backend.md) |
| `format`, `editor` | tools | [Tools](tools.md) |
| `test` | tests | [Testing](testing.md) |
| `fn`, `memo fn`, `record`, `enum` | helper code | [Helper code](helpers.md) |
| `use`, `extends`, `option` | structure | this page |

Declarations can be in any order. Only the first `rule` is special: it is the start rule. Everything except the header and one rule is optional.

## Using other files

```ling
language Tiny

use "types.ling"
use "constructs/loops.ling"
use std.c.preprocessor
```

`use` with a path in quotes includes a file of your own; paths are relative to the current file. `use std.…` includes a piece that comes with Ling.

An included file has no `language` header. All files share one set of names. To avoid clashes between shared files, give one a prefix:

```ling
use "loops.ling" as Loops

rule Stmt {
  Repeat = "repeat" count:Expr body:Block      => Loops.Repeat(count, body)
}
```

A common way to divide a large language:

```text
java/
  java.ling            header, settings, `use` lines
  lexical.ling         tokens
  expressions.ling
  statements.ling
  declarations.ling
  types.ling           types, overloading, conversions
  checks.ling
  optimize.ling
  lib/                 the standard library, in Java
  tests/
```

## Building on another language

`extends` starts from a complete language and changes it:

```ling
language TypedTiny extends "../tiny/tiny.ling" {
  files: "*.ttiny"
}

types {
  mode: static
}

// Add cases to a rule
extend rule Expr {
  Cast = value:Expr "as" type:Type                                    => Cast(value, type)
}

// Replace a case or a whole rule
replace Stmt.Let = "let" name:Name ":" type:Type "=" value:Expr ";"   => Let(name, value, type: type)

// Remove a case
remove Stmt.Print

// Add levels to an operator table
extend operators Expr {
  after "+": left "|>" => (x, f) => Call(f, [x])
}
```

- Settings blocks are merged; the new value wins.
- `extend rule`, `replace` and `remove` also work on tokens and whole rules (`replace token Name = …`, `replace rule Param = …`).
- `after "+"` means one level tighter than `+`; `before "+"` means one level looser.
- Tests of the original language are run too, unless you write `remove tests`. This shows whether you broke something.

TypeScript is [defined this way](../languages/typescript.md) on top of JavaScript, and C++ [on top of C](../languages/cpp.md).

## Languages inside languages

A rule from another language can be used directly:

```ling
language Page

use language "sql/sql.ling" as Sql

rule Expr {
  Query = "sql" "{" query:Sql.Query "}"        => RunQuery(query)
}
```

Tokens and keywords of the inner language apply only inside `Sql.Query`. Its meanings work in your language because both use Core. `RunQuery` stands for a construct of your own.

## Compiler options

Declare options for the compiler you build:

```ling
option release: bool = false        "make the program fast; skip overflow checks"
option std: "11" | "17" | "23" = "17"      "the language version"
option define: list<text> = []      "define a macro"
```

```console
$ tiny build main.tiny --release --std=23 --define A --define B
```

Read them in helper code and grammar conditions with `setting("release")`, or by name in a settings block:

```ling
rule Stmt {
  Defer = "defer" body:Stmt when setting("std") == "23"       => Defer(body)
}
behavior {
  overflow: if release { wrap } else { trap }
}
```

## Pieces that come with Ling

| Piece | Contains |
|---|---|
| `std.c.preprocessor` | the C preprocessor |
| `std.c.headers` | reading C header files |
| `std.c.expressions` | C's operators and conversions, shared by C, C++, Java and JavaScript |
| `std.cpp.names` | C++ name mangling, for linking with other compilers |
| `std.macros.code` | syntax as a value |
| `std.runtime.…` | the [runtime library](modules.md#lings-runtime-library) |

**Next:** [Tools](tools.md)
