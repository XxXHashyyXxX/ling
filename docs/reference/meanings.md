# Meanings reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

The part after `=>` says what a piece of syntax means. There are four ways to write it, from simplest to most powerful:

1. [Leave it out](#1-leave-it-out), when a case only wraps another.
2. [Name a Core node](#2-name-a-core-node). This covers most cases.
3. [Write it in your own language](#3-write-it-in-your-own-language), for shorthand syntax.
4. [Use a construct](#writing-your-own-construct), when Core has nothing that fits.

## 1. Leave it out

With one part, a case means the same as that part:

```ling
rule Stmt {
  Do = value:Expr ";"
}
rule Program = Stmt*
```

A repeated part means "do these in order".

A rule with several parts and no `=>` has no meaning of its own. That is fine if its parent reads the parts:

```ling
rule Header = name:Name "(" params:Param,* ")"

rule Item {
  Fn = "fn" header:Header body:Block   => Function(header.name, header.params, body)
}
```

If a meaning is needed and missing, `ling check` says so:

```text
Error: `Stmt.Swap` has 2 parts but no meaning
   ╭─[tiny.ling:14:33]
14 │   Swap = "swap" a:Expr b:Expr ";"
   │                                 ┬
   │                                 ╰── add `=>` and say what it does
───╯
```

## 2. Name a Core node

```ling
rule Stmt {
  Let   = "let" name:Name "=" value:Expr ";"   => Let(name, value)
  While = "while" cond:Expr body:Block         => While(cond, body)
}
```

The [Core reference](core.md) lists every node. Nodes can be nested, and lists are written with brackets:

```ling
rule Stmt {
  Until  = "until" cond:Expr body:Block        => While(Not(cond), body)
  Repeat = "repeat" body:Block "until" cond:Expr ";"
         => DoWhile(body, Not(cond))
  For    = "for" "(" init:Stmt cond:Expr ";" step:Expr ")" body:Block
         => Block([init, While(cond, body, step: step)])
}
```

Small decisions can be made with `if` and `match`. In small letters these run inside the compiler and choose what to build; the capitalised `If` and `Match` build code that runs in the program:

```ling
Decl = keyword:("let" | "var" | "const") name:Name "=" value:Expr ";"
     => if keyword == "const" { Const(name, value) }
        else { Let(name, value, mutable: keyword == "var") }
```

> **The rule of thumb:** a name with a Capital is a piece of the program being compiled. A name in small letters runs inside the compiler.

## 3. Write it in your own language

Text between backticks is a piece of a program *in the language you are defining*. `$name` inserts a part. This is called a **quote**.

```ling
rule Stmt {
  If     = "if" cond:Expr then:Block ("else" otherwise:Block)?   => If(cond, then, otherwise)
  While  = "while" cond:Expr body:Block                          => While(cond, body)

  Unless = "unless" cond:Expr body:Block     => `if !($cond) $body`
  Swap   = "swap" a:Expr "," b:Expr ";"      => `{ let old = $a; $a = $b; $b = old; }`
  Times  = count:Expr "times" body:Block     => `{
                                                   let i = 0;
                                                   while i < $count { $body i = i + 1; }
                                                 }`
}
```

Quotes are the easiest way to add shorthand syntax: write what the programmer would have typed without it.

**Names in quotes are safe.** The `old` in `Swap` is a different variable from any `old` in the program, so `swap old, new;` works.

**Quotes are checked.** They are parsed with your grammar when you run `ling check`, so a typing mistake inside a quote is reported in your `.ling` file, not while somebody compiles a program.

**Errors point to the right place.** If `$cond` is not a yes/no value, the message shows the condition the programmer wrote and mentions `unless`, not the hidden `if`.

More quote syntax:

| Write | Meaning |
|---|---|
| `$x` | inserts the node `x` |
| `$xs...` | inserts every node of the list `xs` |
| `$xs,...` | the same, separated by commas |
| `${x.name}` | inserts the result of a helper expression |
| `$$` | a plain dollar sign |
| `` Expr`…` `` | says which rule to read the quote with |
| ` ``…`` ` | double backticks, for languages that use backticks |

Ling works out which rule to use from the place where the quote appears. Name the rule when it cannot: ``Pattern`_` ``.

A list in a quote:

```ling
Pipeline = "pipe" first:Expr "through" "{" steps:Name,+ "}"
         => steps.fold(first, (value, step) => Expr`$step($value)`)

Debug    = "debug" "(" args:Expr,* ")" ";"
         => Stmt`print format($args,...);`
```

A quote can only use syntax that your language has. If your language has no loops, build the node from Core instead.

## Writing your own construct

A `construct` is a new building block. Use one when the typing or the error messages need to be special, or when code must be built by a small calculation.

```ling
rule Expr {
  Elvis = value:Expr "?:" fallback:Expr      => Elvis(value, fallback)
}

construct Elvis(value: Node, fallback: Node) {
  type {
    let inner = match infer(value) {
      OptionType(inner) => inner
      other => fail "`?:` needs a value that can be empty, but this is {other}" at value
    }
    check(fallback, inner)
    inner
  }
  lower {
    let v = once(value)
    If(IsNil(v), fallback, Unwrap(v))
  }
}
```

A construct has up to three parts, and all but `lower` can be left out:

| Part | Answers | If left out |
|---|---|---|
| `scope { … }` | Which names does this declare, and where are they visible? | It declares nothing, and its parts see the names around it |
| `type { … }` | What type does it have, and what must be true of its parts? The last line is the type | The type of the lowered code |
| `lower { … }` | What does it turn into? The last line is the result | Required |

The body of each part is [helper code](helpers.md).

Parameters have one of these types:

| Type | Accepts |
|---|---|
| `Node` | any piece of the program |
| `Name` | a name |
| `Type` | a type |
| `text`, `int`, `bool` | plain values |
| `list<…>` | several |
| `…?` | optional; `none` when missing |

A parameter can have a default: `construct Retry(body: Node, times: int = 3)`.

### `scope`: declaring names

A list comprehension declares a name that is visible in some of its parts and not in others:

```ling
rule Expr {
  Comp = "[" item:Expr "for" name:Name "in" source:Expr ("if" cond:Expr)? "]"
       => Comprehension(item, name, source, cond)
}

construct Comprehension(item: Node, name: Name, source: Node, cond: Node?) {
  scope {
    visit source                 // `name` is not visible here
    inside {
      declare name
      visit cond
      visit item
    }
  }
  type {
    let element = element_type(source)
    set_type(name, element)
    if cond is some(c) { check(c, bool) }
    ListType(infer(item))
  }
  lower {
    let out  = fresh("out")
    let add  = Append(Var(out), item)
    let body = match cond {
      none    => add
      some(c) => If(c, add)
    }
    Block([
      Let(out, ListLit([])),
      ForEach(name, source, body),
      Var(out),
    ])
  }
}
```

| Statement | Does |
|---|---|
| `declare name` | makes the name visible from here to the end of the scope |
| `declare name as type` | the same, for a [type name](names.md#separate-worlds-for-names) |
| `visit part` | looks up the names used in that part |
| `inside { … }` | opens a nested scope |

### `type`: checking

Two functions do most of the work:

- `infer(node)` finds the type of a part.
- `check(node, type)` requires a part to have a type, and reports an error if it does not.

The rest are described in [typing functions](types.md#typing-functions).

```ling
construct Between(value: Node, low: Node, high: Node) {
  type {
    let t = infer(value)
    require(ordered(t), "`between` compares values, but {t} has no order", at: value)
    check(low, t)
    check(high, t)
    bool
  }
  lower {
    let v = once(value)
    And(Ge(v, low), Le(v, high))
  }
}
```

### `lower`: building code

Build the result from Core nodes, quotes or other constructs. These helpers are available:

| Helper | Does |
|---|---|
| `once(node)` | evaluates a part one time and gives a node that can be reused |
| `fresh("hint")` | a new name that cannot clash |
| `type_of(node)` | the type found earlier |
| `constant(node)` | the value, if known at compile time, otherwise `none` |
| `node.copy()` | a second copy of a part, for code that is meant to appear twice |
| `enclosing(Function)` | the nearest enclosing node of that kind, or `none` |

> **Use `once` whenever a part appears twice.** Without it, `f() between 1 and 5` would call `f` twice. `ling check` warns when a part is used more than once without `once` or `copy`.

Different code for different types:

```ling
construct Show(value: Node) {
  type { infer(value); TypeName("Text") }
  lower {
    match type_of(value) {
      TypeName("Bool") => If(value, TextLit("yes"), TextLit("no"))
      ListType(_)      => Call(Var("join"), [value, TextLit(", ")])
      _                => Interpolate([value])
    }
  }
}
```

### Generating code in a loop

`lower` can calculate. This one unrolls `repeat 4 { … }` at compile time when the count is a small constant:

```ling
construct Repeat(count: Node, body: Node) {
  type { check(count, i64); unit }
  lower {
    match constant(count) {
      some(n) if n <= 8 => Seq([body.copy() for _ in 0..n])
      _ => ForEach(fresh("i"), Range(IntLit(0), count), body)
    }
  }
}
```

### Replacing a Core node

If your language needs a small change to a Core node, declare a construct with the same name and use `Core.` for the original:

```ling
// Every `while` loop also counts how often it runs
construct While(cond: Node, body: Node, step: Node?, label: Name?) {
  lower {
    let counted = Block([Call(Var("count_loop"), []), body])
    Core.While(cond, counted, step: step, label: label)
  }
}
```

### Sharing constructs

Constructs are declared at the top level, so they can be put in a file of their own and [shared between languages](language-files.md#using-other-files).

## Which one should I use?

| Situation | Use |
|---|---|
| Core has a node for it | the Core node |
| It is a shorter way to write something your language can already say | a quote |
| It needs its own typing rule or error message | a construct |
| It needs different code depending on types or constants | a construct |
| It is only about speed | an [optimization](optimizations.md) |

**Next:** [Names](names.md) · [Types](types.md) · [Core reference](core.md)
