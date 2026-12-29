# How Ling works

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

Ten minutes of reading that make everything else easier.

## The idea

Compilers for very different languages do mostly the same things. They split text into words, find the structure, connect names, check types, handle `if` and functions and memory, and produce machine code. What differs is how the language *looks* and a limited number of decisions about how it *behaves*.

Ling contains the common part. You write the part that differs:

| Question | You write |
|---|---|
| What does it look like? | [`rule`](../reference/grammar.md) |
| What does each piece mean? | [`=>` and a Core node](../reference/meanings.md) |
| What are the rules for names, types and memory? | settings in [`names`](../reference/names.md), [`types`](../reference/types.md) and [`behavior`](../reference/behavior.md) |
| What is special about it? | [`construct`](../reference/meanings.md#writing-your-own-construct), [`check`](../reference/checks.md), [`optimize`](../reference/optimizations.md) |

A small language needs only the first two.

## From text to program

Take this program:

```text
let x = 2 + 3;
print x * 2;
```

**1. Tokens.** The text becomes words: `let` `x` `=` `2` `+` `3` `;` and so on.

**2. Tree.** Your grammar gives them structure:

```text
Program
├─ Stmt.Let
│  ├─ name: x
│  └─ value: Expr +
│     ├─ left:  Expr.Int 2
│     └─ right: Expr.Int 3
└─ Stmt.Print
   └─ value: Expr *
      ├─ left:  Expr.Var x
      └─ right: Expr.Int 2
```

**3. Core.** The part after `=>` turns each piece into building blocks that Ling understands:

```ling
Let(x, Add(IntLit(2), IntLit(3)))
Print(Mul(Var(x), IntLit(2)))
```

**4. Names and types.** Ling connects the `x` in `Var(x)` with its `Let`, finds that everything is an `Int`, and reports any mistakes. It can do this because it knows what `Let` and `Mul` are.

**5. Optimizations.** First your rules, then the built-in ones.

**6. Machine code.** LLVM produces the program.

`ling show tree`, `ling show types`, `ling show core` and `ling show llvm` let you look at every step.

## Core is the centre

Everything in Ling happens at Core. That has useful consequences:

- **Syntax is separate from meaning.** Python's `while x:` and C's `while (x) {}` are both `While`. They get the same quality of checking and code.
- **New syntax is cheap.** If you can express it with building blocks that exist, you are finished. Errors, debugging, editor support and optimization are included.
- **You can always go further.** If Core does not have what you need, a `construct` adds it, and is treated like a built-in node from then on.

There are about 200 Core nodes, but nobody has to know them all. Ten are enough for a first language: `Let`, `Var`, `Assign`, `IntLit`, `If`, `While`, `Block`, `Function`, `Call`, `Return`.

## Capital letters and small letters

Ling files describe two things: the program being compiled, and decisions made while compiling it. The first letter tells you which:

```ling
if keyword == "const" { Const(name, value) } else { Let(name, value) }
```

- `if` is small: the *compiler* decides, once.
- `Const` and `Let` are capitals: they are pieces of the *program*.

And `If(cond, a, b)` with a capital makes an `if` that the program decides each time it runs.

## Three levels of effort

For any feature, start at the top and go down only if you have to:

| Level | Example | Effort |
|---|---|---|
| **Name it** | `=> While(cond, body)` | one line |
| **Describe it in your own language** | `` => `while !($cond) $body` `` | one line |
| **Build it** | `construct Elvis(…) { type { … } lower { … } }` | 10 to 50 lines |

A typical language is 90% the first level.

## What Ling does not do for you

- **Design your language.** It can say that a grammar is ambiguous, not that it is unpleasant.
- **Write your standard library.** It connects C libraries and brings a [runtime library](../reference/modules.md#lings-runtime-library), but the functions that give your language its character are yours.
- **Finish the last 5% of a large existing language.** A useful subset of Python is a few days of work. Behaving like Python in *every* detail, and running its existing packages, is not. The [language guides](../languages/README.md) say where the limits are.

## Words used in this documentation

| Word | Meaning |
|---|---|
| **token** | a word of a program, such as `while`, `42` or `+` |
| **rule** | a description of a piece of syntax |
| **case** | one of several shapes in a rule; `Stmt.While` |
| **label** | the name of a part: the `cond` in `cond:Expr` |
| **node** | one piece in a tree |
| **Core** | Ling's built-in building blocks |
| **meaning** | what is after `=>` |
| **quote** | a piece of program in your own language, between backticks |
| **construct** | a building block that you add |
| **lowering** | replacing something with simpler building blocks |

**Next:** [Your first language](first-language.md)
