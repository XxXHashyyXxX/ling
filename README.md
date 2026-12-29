# Ling

**A programming language for making programming languages.**

You describe what your language looks like and what each piece means. Ling gives you the rest: a parser, error messages, type checking, tests, an interactive mode and an optimizing compiler that produces native programs through LLVM.

> ### Project status
> **First version.** Both tutorials, the cookbook languages and everything on this page that is not marked *(planned)* work and are tested, on Linux. The design goes further than the implementation: there is no formatter, editor support or debugger connection yet, and no ownership, async or laziness. [What works today](docs/status.md) has the full list, and `ling` tells you when a definition uses something that is missing.

```console
$ cargo install --path .        # needs LLVM 23; see "Getting started"
$ ling new tiny && cd tiny
$ ling run examples/hello.tiny
```

## A complete language

```ling
language Tiny

rule Program = Stmt*

rule Stmt {
  Let    = "let" name:Name "=" value:Expr ";"                => Let(name, value)
  Set    = target:Expr "=" value:Expr ";"                    => Assign(target, value)
  Print  = "print" value:Expr ";"                            => Print(value)
  If     = "if" cond:Expr then:Block ("else" otherwise:Block)?   => If(cond, then, otherwise)
  While  = "while" cond:Expr body:Block                      => While(cond, body)
  Fn     = "fn" name:Name "(" params:Param,* ")" body:Block  => Function(name, params, body)
  Return = "return" value:Expr? ";"                          => Return(value)
}

rule Block = "{" body:Stmt* "}"                              => Block(body)
rule Param = name:Name                                       => Param(name)

rule Expr {
  Int    = value:Integer                                     => IntLit(value)
  Text   = value:String                                      => TextLit(value)
  Var    = name:Name                                         => Var(name)
  Call   = callee:Expr "(" args:Expr,* ")"                   => Call(callee, args)
  Group  = "(" inner:Expr ")"                                => inner

  operators {
    left   "==", "!=", "<", "<=", ">", ">="
    left   "+", "-"
    left   "*", "/", "%"
    prefix "-"
  }
}
```

That is the whole definition. On the left of `=>` is what the programmer writes, and on the right is what it means. Now there is a language in which you can write this:

```text
fn fib(n) {
  if n < 2 { return n; }
  return fib(n - 1) + fib(n - 2);
}

print "The 30th Fibonacci number:";
print fib(30);
```

```console
$ ling run fib.tiny            # compile and run
The 30th Fibonacci number:
832040
$ ling build                   # make a stand-alone compiler for Tiny
Built ./tiny (tiny 0.1.0)
$ ./tiny build fib.tiny -o fib # which makes native programs
```

And when somebody makes a mistake, it helps, although you never wrote an error message:

```text
Error: there is no `fob` here
   ╭─[fib.tiny:7:7]
 7 │ print fob(30);
   │       ─┬─
   │        ╰── not declared
───╯
  help: did you mean `fib`?
```

## Why it is this short

Compilers for different languages mostly do the same things. Ling knows about 200 building blocks, such as `Let`, `If`, `Function`, `Class`, `Match`, `Await` and `Borrow`. Each brings its own scoping, type rules, error messages, code generation and debug information. You connect your syntax to them.

| You write | Ling does |
|---|---|
| the grammar | lexing, parsing, error recovery, syntax trees |
| what each piece means | name lookup, type checking and inference, code generation |
| settings, where the defaults do not fit | garbage collection, exceptions, generics; *(planned)* reference counting, ownership, async |
| optimizations only you can know | all the usual ones |
| | interactive mode, tests, a stand-alone compiler; *(planned)* formatter, language server, debugger information |

## A short tour

### Settings instead of subsystems

The big decisions are a word each:

```ling
types {
  mode: inferred          // static, inferred, gradual or dynamic
  generics: specialize    // (planned) templates, erase, dictionary, keep
}
behavior {
  memory: gc              // (planned) counted, owned with borrow checking, manual, arena
  errors: exceptions      // traps, results or exceptions
  evaluation: strict      // (planned) lazy
  overflow: trap          // trap, wrap, saturate or undefined; (planned) grow
}
layout {
  style: indent           // free, lines, semicolons, indent or offside
}
```

→ [Types](docs/reference/types.md) · [Behavior](docs/reference/behavior.md) · [Layout](docs/reference/layout.md)

### New syntax, explained in your own language

Text between backticks is code in the language you are making:

```ling
Unless = "unless" cond:Expr body:Block    => `if !($cond) $body`
Swap   = "swap" a:Expr "," b:Expr ";"     => `{ let old = $a; $a = $b; $b = old; }`
```

`old` cannot clash with a variable in the program, and type errors point to what the programmer wrote.

→ [Meanings](docs/reference/meanings.md)

### Optimizations, written the same way

LLVM knows that `x * 8` can be a shift. It does not know that your `reverse` undoes itself. You do:

```ling
optimize lists {
  `reverse(reverse($xs))`    => `$xs`
  `map(map($xs, $f), $g)`    => `map($xs, |x| $g($f(x)))`    when pure(f) and pure(g)
}
```

`ling trace` shows which rule changed what. *(Planned:)* `ling test --rules` tries both sides of each rule with random values, to find rules that change results.

→ [Optimizations](docs/reference/optimizations.md)

### Building blocks of your own

When nothing built in fits, add it. A `construct` says how something is checked and what it turns into:

```ling
rule Expr {
  Elvis = value:Expr "?:" fallback:Expr       => Elvis(value, fallback)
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

→ [Writing a construct](docs/reference/meanings.md#writing-your-own-construct)

### Checks that know your rules

```ling
check no_empty_loops(loop: While) {
  if loop.body.is_empty() {
    warn "this loop does nothing" at loop
      help "remove it, or put something in its body"
  }
}
```

→ [Checks](docs/reference/checks.md) · [Diagnostics](docs/reference/diagnostics.md)

### Languages built on languages

```ling
language TypedTiny extends "tiny.ling"

extend rule Expr {
  Cast = value:Expr "as" type:Type            => Cast(value, type)
}
```

→ [Language files](docs/reference/language-files.md)

### Tests next to the language

```ling
test "precedence" {
  parse  `1 + 2 * 3` like `1 + (2 * 3)`
  run    `print 1 + 2 * 3;` prints "7"
  reject `print x;` with "there is no `x` here"
}
```

→ [Testing](docs/reference/testing.md)

## Can it make a real language?

A language of your own: yes, see the [second tutorial](docs/learn/bigger-language.md) and [`examples/`](examples). For existing languages, the design is worked out against eight of them, chosen because each one is difficult in a different way. **These guides are ahead of the implementation**; [status](docs/status.md#what-that-means-for-the-language-guides) says how far each one gets today.

| Guide | The difficult part | In Ling |
|---|---|---|
| [C](docs/languages/c.md) | `T * x;` depends on whether `T` is a type | `when names_type(name)` |
| [C++](docs/languages/cpp.md) | templates and overloading | `generics: templates`, `overloads: by_type` |
| [Rust](docs/languages/rust.md) | ownership | `memory: owned` |
| [Java](docs/languages/java.md) | erased generics, checked exceptions | `generics: erase`, `checked: true` |
| [JavaScript](docs/languages/javascript.md) | optional semicolons, prototypes | `style: semicolons`, `objects: prototypes` |
| [TypeScript](docs/languages/typescript.md) | types that calculate | `typeform` with `reduce` |
| [Python](docs/languages/python.md) | indentation, everything changes at run time | `style: indent`, `mode: dynamic` |
| [Haskell](docs/languages/haskell.md) | layout, laziness, type classes | `style: offside`, `evaluation: lazy`, `generics: dictionary` |

**How long it should take**, as a design goal: under an hour for a first small language, a few days to a few weeks for a complex one of your own. Existing languages are different. A useful subset takes days or weeks, but matching every detail of C++ and its libraries takes years with any tool. Each guide has a section called *What is left* that says what is not covered.

## Documentation

**Learn**

1. [Getting started](docs/learn/getting-started.md): five minutes to a first result
2. [How Ling works](docs/learn/concepts.md): the ideas behind it
3. [Your first language](docs/learn/first-language.md): the one-hour tutorial, for beginners
4. [A bigger language](docs/learn/bigger-language.md): types, enums, matching, modules
5. [Cookbook](docs/learn/cookbook.md): short recipes and five tiny languages
6. [What works today](docs/status.md): and what does not yet

**Look up**

| Syntax | Meaning | Speed and quality | Everything else |
|---|---|---|---|
| [Grammar](docs/reference/grammar.md) | [Meanings](docs/reference/meanings.md) | [Optimizations](docs/reference/optimizations.md) | [Language files](docs/reference/language-files.md) |
| [Layout](docs/reference/layout.md) | [Core](docs/reference/core.md) | [Checks](docs/reference/checks.md) | [Modules and libraries](docs/reference/modules.md) |
| [Syntax summary](docs/reference/syntax.md) | [Names](docs/reference/names.md) | [Diagnostics](docs/reference/diagnostics.md) | [Macros](docs/reference/macros.md) |
| | [Types](docs/reference/types.md) | [Testing](docs/reference/testing.md) | [Tools](docs/reference/tools.md) |
| | [Behavior](docs/reference/behavior.md) | | [Backend](docs/reference/backend.md) |
| | [Helper code](docs/reference/helpers.md) | | |

**Try**: [`examples/`](examples) has ten small languages, each with programs and tests.

**Understand**: [What works today](docs/status.md) · [Design notes](docs/design.md) · [All documentation](docs/README.md)
