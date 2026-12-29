# Optimizations reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

You get the usual optimizations without writing anything. This page is about the ones only you can know, because they depend on what your language *means*.

**Contents:** [What you get for free](#what-you-get-for-free) · [Rewrite rules](#rewrite-rules) · [Conditions](#conditions) · [Core patterns](#patterns-on-core-nodes) · [How rules are applied](#how-rules-are-applied) · [Is my rule correct?](#is-my-rule-correct) · [Search](#searching-for-the-best-version) · [Passes](#passes) · [Program-wide passes](#passes-over-the-whole-program) · [Seeing the effect](#seeing-the-effect)

## What you get for free

| Done by Ling | Done by LLVM |
|---|---|
| closures and iterators without allocation where possible | inlining, constant folding |
| objects that never escape go on the stack | removing dead and repeated code |
| direct calls when only one method is possible | moving work out of loops, unrolling |
| match statements as decision trees | vectorization |
| removal of repeated bounds and empty checks | register allocation, instruction selection |
| removal of cancelling reference counts | tail calls |
| strictness analysis for lazy languages | link-time optimization |

So **do not** write rules for `x * 1`, `x * 8`, `2 + 3` or unused variables.

**Do** write rules for facts about your own library and constructs:

- `reverse(reverse(xs))` is `xs`
- two `map` calls in a row can be one
- a matrix product is cheaper in another order
- a query that sorts and then takes one item only needs the minimum

## Rewrite rules

Write what to look for and what to replace it with, in your own language:

```ling
optimize lists {
  `reverse(reverse($xs))`       => `$xs`
  `map(map($xs, $f), $g)`       => `map($xs, |x| $g($f(x)))`
  `length(map($xs, $f))`        => `length($xs)`       when pure(f)
  `filter($xs, |$x| true)`      => `$xs`
  `sort(sort($xs))`             => `sort($xs)`
}
```

- `$xs` matches any expression and gives it a name.
- The same name twice, as in `` `$x - $x` ``, matches only if both parts are equal and have no side effects.
- `$args...` matches the rest of a list.
- Patterns match the *meaning*. Extra brackets, comments and other spellings of the same thing make no difference.
- Functions are matched by declaration. If a program defines its own `reverse`, the rule leaves it alone.

Rules can match statements:

```ling
optimize output {
  `print $a; print $b;`                    => `print $a + "\n" + $b;`   when is_text(a) and is_text(b)
  `if $c { return true; } return false;`   => `return $c;`
}

fn is_text(x: Node) -> bool = type_of(x) == TypeName("Text")
```

A match inside a list of statements can have others before and after it.

## Conditions

`when` takes any [helper code](helpers.md) that gives a `bool`. Useful tests:

| Function | True or gives |
|---|---|
| `pure(x)` | has no side effects and always finishes |
| `readonly(x)` | may read memory but changes nothing |
| `constant(x)` | the value if known at compile time, otherwise `none` |
| `type_of(x)` | its type |
| `uses(x, name)` | whether `x` mentions the name |
| `count_uses(name)` | how often a variable is used |
| `in_loop(x)` | whether it runs repeatedly |
| `range_of(x)` | the known smallest and largest value |
| `no_alias(a, b)` | whether two places in memory cannot overlap |
| `cost(x)` | an estimate of the time it takes |

```ling
optimize lookups {
  // A search in a sorted constant list can be a binary search
  `contains($xs, $x)` => `binary_search($xs, $x)`
    when constant(xs) is some(items) and is_sorted(items) and items.length > 16
}

fn is_sorted(items: list<int>) -> bool = items.pairs().all((a, b) => a <= b)
```

## Patterns on Core nodes

To match something no syntax in your language can express, use [Core nodes](core.md). Small letters give names to parts and `_` matches anything:

```ling
optimize bits {
  // Is n a power of two? The common spelling with a remainder
  Eq(Rem(x, IntLit(n)), IntLit(0)) => Eq(BitAnd(x, IntLit(n - 1)), IntLit(0))   when is_power_of_two(n)

  // a*b + a*c  =>  a*(b + c)
  Add(Mul(a, b), Mul(a, c))        => Mul(a, Add(b, c))    when type_of(a).is_integer()
}
```

For nodes where the order does not matter (`Add`, `Mul`, `And`, `Or`, `Eq`, `BitAnd`, `BitOr`, `BitXor`), both orders are tried when it is safe.

Constructs of your own can be matched too, before they are lowered:

```ling
optimize comprehensions {
  // [x for x in xs]  =>  copy(xs)
  Comprehension(Var(x), x, source, none) => Call(Var("copy"), [source])
}
```

## How rules are applied

Rules are applied from the inside out, and again until nothing changes. When several rules match one place, the one listed first is used.

Settings go at the top of the block:

```ling
optimize lists {
  stage: early
  level: 1
  …
}
```

| Setting | Values | Meaning |
|---|---|---|
| `stage` | `early`, `middle` (default), `late` | `early` is before inlining, when calls such as `map` are still visible. `late` is just before LLVM |
| `level` | `0` to `3` (default `1`) | the lowest `-O` level that uses the block |
| `strategy` | `simplify` (default), `once`, `search` | `once` tries each place a single time; `search` is explained [below](#searching-for-the-best-version) |

**Library rules usually belong in `stage: early`.** After inlining, `reverse` may already have become a loop.

Rules that undo each other would run forever. `ling check` looks for such loops, and a compiler you build stops after 100 rounds and names the rules:

```text
Warning: these rules can undo each other
   ╭─[tiny.ling:40:3]
40 │   `$a + $b` => `$b + $a`
   │   ──────────┬───────────
   │             ╰── turns `x + y` into `y + x`, which this rule matches again
───╯
  help: add a condition, or use `strategy: search`
```

## Is my rule correct?

A wrong rule makes correct programs give wrong answers. Ling helps in three ways.

1. **Types.** Both sides must have the same type. This is always checked.
2. **Side effects.** If a rule removes, repeats or reorders `$x`, Ling requires `x` to be pure. Without `when pure(x)`, the rule is applied only where `x` happens to be pure.
3. **Trying it out** *(planned)*. `ling test --rules` runs both sides with many random values and reports any difference:

```text
rule `lists` line 3: `average($xs)` => `sum($xs) / length($xs)`
  differs for xs = []
    before: 0
    after:  stops with "division by zero"
```

Trying things out finds mistakes; it does not prove a rule correct.

Rules that change results slightly, as is common with floats, have to say so. They are then only used with `float_math: fast`:

```ling
optimize float_tricks {
  `($a + $b) + $c` => `$a + ($b + $c)`   when type_of(a).is_float() and approximate
}
```

## Searching for the best version

*This part is planned; it does not work yet.*

Sometimes the best result can only be reached through a step that looks worse. With `strategy: search`, Ling keeps all versions at once (a technique called *equality saturation*) and picks the cheapest at the end:

```ling
optimize matrices {
  strategy: search
  limit: 10_000                       // most versions to keep

  `($a @ $b) @ $c`          <=> `$a @ ($b @ $c)`
  `transpose($a @ $b)`      <=> `transpose($b) @ transpose($a)`
  `transpose(transpose($a))` => `$a`

  cost `$a @ $b`       = rows(a) * columns(a) * columns(b)
  cost `transpose($a)` = rows(a) * columns(a)
}

fn rows(m: Node) -> int    = type_of(m).args[1].value ?? 1000
fn columns(m: Node) -> int = type_of(m).args[2].value ?? 1000
```

`<=>` works in both directions. It is only allowed with `search`, where rules that undo each other are harmless. Anything without a `cost` line uses the built-in estimate.

For a product of matrices with sizes 1000×2, 2×1000 and 1000×2, this chooses the order that needs 8,000 multiplications instead of the one that needs 4,000,000.

## Passes

A `pass` is for changes that a single pattern cannot describe. It is a function that receives a node and gives back a new one. Trees are never changed in place.

```ling
// Compute `length(xs)` once, before the loop, if the loop does not change xs
pass hoist_length(loop: While) {
  let calls = loop.cond.find(`length($xs)`)
  if calls.is_empty() { return loop }

  let list = calls[0].xs
  if loop.body.changes(list) { return loop }

  let n = fresh("length")
  return Block([
    Let(n, calls[0]),
    loop.with(cond: loop.cond.replace(calls[0], Var(n))),
  ])
}
```

The parameter type says which nodes the pass is run on: a Core node (`While`), a construct (`Comprehension`), a whole `Function`, or the [`Program`](#passes-over-the-whole-program).

| On any node | Gives |
|---|---|
| `node.find(pattern)` | every match inside; a quote, a Core pattern or a kind such as `Call` |
| `node.replace(old, new)` | a copy with one part replaced |
| `node.rewrite(n => …)` | a copy with a function applied to every part, inside out |
| `node.with(part: new)` | a copy with one labelled part changed |
| `node.changes(x)` | whether running it can change `x` |
| `node.children`, `node.parent`, `node.span` | the parts, the enclosing node, the source position |

Passes accept the same settings as rules, and can use an [analysis](checks.md#analyses):

```ling
// Remove assignments whose value is never read
pass dead_assignments(f: Function) {
  stage: late
  let live = live_variables(f)
  return f.rewrite(node => match node {
    Assign(Var(x), value) if not live.after(node).contains(x) =>
      if pure(value) { Nothing() } else { value }
    _ => node
  })
}
```

## Passes over the whole program

```ling
// If a class is never extended, its methods can be called directly
pass seal_classes(program: Program) {
  let parents = program.find(Class).flat_map(c => c.parents).to_set()
  return program.rewrite(node => match node {
    Class(name, ...) if not parents.contains(name) => node.with(final: true)
    _ => node
  })
}
```

A `Program` pass sees all files at once, so it runs at link time, with `--whole-program`.

## Running order

Within one stage, blocks run in the order they appear in the file. To state an order across files, or to switch something off:

```ling
pipeline {
  run lists before hoist_length
  off ling.stack_objects               // a built-in Ling optimization
  off llvm.loop_unroll                 // an LLVM optimization
}
```

## Seeing the effect

```console
$ ling show core main.tiny              # after all your rules
$ ling show core main.tiny --before     # before them
$ ling trace main.tiny                  # which rule changed what
main.tiny:4:12  lists rule 2       map(map(names, trim), upper)  =>  map(names, |x| upper(trim(x)))
main.tiny:9:3   pass hoist_length  While(…)                      =>  Block(…)
```

Test a rule like any other feature:

```ling
test "two maps become one" {
  optimize `map(map(a, f), g)` into `map(a, |x| g(f(x)))`
}
```

**Next:** [Checks](checks.md) · [Testing](testing.md)
