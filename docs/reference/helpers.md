# Helper code reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

Most of a Ling file is declarations. When you need a calculation, for a condition, a construct, a check or a pass, you write *helper code*. It runs inside the compiler, not in the programs being compiled.

It is a small language on purpose. If you have used Python, JavaScript, Rust or Kotlin, you can read it already.

**Contents:** [Functions](#functions) · [Values](#values) · [Text](#text) · [Decisions](#decisions) · [Loops](#loops) · [Matching](#matching) · [Records and enums](#records-and-enums) · [Missing values](#missing-values) · [Nodes](#working-with-nodes) · [attempt](#attempt) · [Remembering results](#remembering-results) · [Built-in methods](#built-in-methods) · [Limits](#what-helper-code-cannot-do)

## Functions

```ling
fn square(n: int) -> int = n * n

fn count_digits(n: int) -> int {
  if n < 10 { return 1 }
  1 + count_digits(n / 10)
}

fn greet(name: text, times: int = 1) -> text = "hello {name} ".repeat(times)
```

- Use `= value` for one expression, or a body in braces.
- In a body, the last line is the result; `return` leaves early.
- Parameter types are required. The result type can be left out if the function gives nothing back.
- Parameters can have defaults, and arguments can be named: `greet("Ada", times: 2)`.

Short functions without a name use `=>`:

```ling
let doubled = numbers.map(n => n * 2)
let total   = numbers.fold(0, (sum, n) => sum + n)
```

## Values

```ling
let name = "Ada"          // cannot change
var count = 0             // can change
count = count + 1

let numbers = [1, 2, 3]
let more    = [0] + numbers + [4]
let ages    = map { "Ada": 36, "Alan": 41 }
let seen    = set("a", "b")
let pair    = ("Ada", 36)
let (who, age) = pair
let squares = [n * n for n in 1..=5 if n != 3]     // [1, 4, 16, 25]
```

| Type | Examples |
|---|---|
| `int` | `42`, any size |
| `float` | `1.5` |
| `bool` | `true`, `false` |
| `text` | `"hello"` |
| `list<T>`, `map<K, V>`, `set<T>` | above |
| `(A, B)` | a pair |
| `T?` | a `T` or `none` |
| `(A) -> B` | a function |
| `Node`, `Name`, `Type`, `Token`, `Span` | pieces of the program being compiled |

Operators: `+ - * / %`, `== != < <= > >=`, `and or not`, `in`, `is`, `??`, `?.`. Whole-number `/` rounds down.

`1..5` is 1 to 4. `1..=5` is 1 to 5. `items[1..]` is everything after the first item.

A function with two parameters can be used on a list of pairs: `pairs.map((a, b) => a + b)`.

Lists, maps and records are values. Changing a copy never changes the original.

## Text

```ling
let who = "Ada"
let line = "hello {who}, {1 + 2} new messages"    // {…} inserts a value
let set_notation = "\{1, 2\}"                      // \{ and \} are plain braces
let long = """
  Several lines.
  The indentation of the first line is removed from all of them.
"""
```

Values are filled in everywhere in helper code and in messages. The text in grammar patterns is always literal.

## Decisions

```ling
if count == 0 {
  warn "nothing to do" at node
} else if count > 100 {
  warn "that is a lot" at node
}

let size = if wide { 64 } else { 32 }
```

`if` in small letters decides something in the compiler. `If(…)` with a capital builds an `if` for the program:

```ling
construct Log(value: Node) {
  lower {
    if setting("release") { Nothing() }                    // decided while compiling
    else { If(Var("verbose"), Print(value)) }              // decided while the program runs
  }
}
```

## Loops

```ling
for item in items { … }
for i in 0..10 { … }
for (key, value) in ages { … }
for (i, item) in items.enumerate() { … }
while not queue.is_empty() { let next = queue.pop() }
```

`break` and `continue` work as usual.

## Matching

`match` compares a value with patterns and uses the first that fits:

```ling
fn describe(n: Node) -> text {
  match n {
    IntLit(0)                     => "zero"
    IntLit(v) if v < 0            => "a negative number"
    Add(a, IntLit(1))             => "one more than {describe(a)}"
    Call(Var(f), [])              => "a call of {f} without arguments"
    Call(Var(f), [first, ..rest]) => "a call of {f} with {rest.length + 1} arguments"
    Let(name, _, mutable: true)   => "the variable {name}"
    `$a * $a`                     => "a square"
    Stmt.While                    => "a while loop"
    _                             => "something else"
  }
}
```

- Small letters give a name to a part, `_` ignores it, and `..rest` takes what is left of a list.
- `Class(name, ...)` ignores all parts that are not mentioned. Optional parts can always be left out.
- [Quotes](meanings.md#3-write-it-in-your-own-language) work as patterns.
- Arms are separated by line breaks, or by commas on one line.
- All cases must be covered; Ling tells you if one is missing.

`is` tests one pattern and makes its names available:

```ling
if node is Add(a, b) and a == b { … }
```

## Records and enums

```ling
record Field_info {
  name: Name
  offset: int
  hidden: bool = false
}

enum Storage {
  Register(number: int)
  Stack(offset: int)
  Nowhere
}

fn place(s: Storage) -> text {
  match s {
    Storage.Register(n) => "r{n}"
    Storage.Stack(o)    => "[sp+{o}]"
    Storage.Nowhere     => "-"
  }
}

let f = Field_info(name: name("size"), offset: 8)
let g = f.with(offset: 16)
```

## Missing values

A value of type `T?` is either a `T` or `none`. It has to be tested before use:

```ling
fn first_param(f: Function) -> text {
  match f.params.first() {
    some(p) => p.name.text
    none    => "nothing"
  }
}

let value = constant(node) ?? 0             // a fallback
let kind  = lookup(name)?.kind              // none if there is no declaration
if constant(node) is some(v) { … }
```

A plain value can be passed where a `T?` is expected.

## Working with nodes

There are two kinds of node. *Syntax nodes* come from your grammar and keep the exact source text. *Core nodes* are the meaning. `Name(…)` always builds a Core node. Syntax nodes are only made by the parser and by quotes.

```ling
node.kind              // "Stmt.While" or "While"
node.cond              // a part, by label or by Core name
node.children          // all direct parts
node.parent            // the node around it, or none
node.span              // position: start_line, start_column, end_line, end_column, file
node.source            // the text as written
node.syntax            // the syntax node a Core node came from
node.type              // same as type_of(node)
```

Building nodes:

```ling
IntLit(5)
Call(Var("max"), [a, b])
Expr`max($a, $b)`
Block([first] + rest)
name("total")          // a Name from text; clashes with the program's own `total`
fresh("total")         // a new Name that cannot clash
```

Keep information about a node with a [remembered function](#remembering-results). Nodes themselves cannot be changed.

## `attempt`

`attempt { … }` runs code that might `fail`. It gives `some(result)`, or `none` if anything failed. Messages are thrown away, and types worked out on the way are undone.

```ling
fn fits(call: Node, f: Function) -> bool = attempt { check_call(call, f) } is some(_)
```

This is how to express "use the first reading that makes sense", for syntax whose meaning depends on types:

```ling
// C#-like: `(a)(b)` is a cast if `a` is a type, otherwise a call
construct CastOrCall(first: Node, second: Node) {
  lower {
    attempt { Cast(second, as_type(first)) } ?? Call(first, [second])
  }
}
```

`as_type(node)` reads an expression as a type and fails if there is no such type.

An `attempt` that is used as a condition keeps the types it worked out if it succeeded.

## Remembering results

`memo fn` stores its results, so the same arguments are only calculated once:

```ling
memo fn layout_of(s: Struct) -> list<Field_info> {
  var offset = 0
  var result = []
  for f in s.fields {
    offset = round_up(offset, align_of(f.type))
    result.push(Field_info(name: f.name, offset: offset))
    offset = offset + size_of(f.type)
  }
  result
}
```

A `memo fn` may call itself. If it depends on its own result, it needs a starting value: `memo fn depth(c: Class) -> int starts 0 { … }`.

## Built-in methods

**Lists:** `length` · `is_empty()` · `first()` · `last()` · `push(x)` · `pop()` · `map(f)` · `filter(f)` · `keep(f)` (map, dropping `none`) · `flat_map(f)` · `fold(start, f)` · `any(f)` · `all(f)` · `find(f)` · `contains(x)` · `index_of(x)` · `sort()` · `sort_by(f)` · `reverse()` · `zip(other)` · `enumerate()` · `pairs()` (each item with the next) · `group_by(f)` · `split_by(f)` (two lists: those that fit, and the rest) · `join(separator)` · `to_set()` · `sum()` · `min()` · `max()`

**Maps:** `length` · `get(key)` (gives `none` if missing) · `map[key]` · `set(key, value)` · `remove(key)` · `contains(key)` · `keys()` · `values()` · `entries()` · `filter(f)` · `merge(other, f)`

**Sets:** `length` · `add(x)` · `remove(x)` · `contains(x)` · `union(other)` · `intersect(other)` · `minus(other)`

**Text:** `length` · `upper()` · `lower()` · `trim()` · `split(separator)` · `starts_with(t)` · `ends_with(t)` · `contains(t)` · `replace(a, b)` · `repeat(n)` · `to_int()` · `to_float()` · `chars()` · `lines()`. For one character: `is_letter()` · `is_digit()` · `is_space()`

**Cursor** (for [`scan` tokens](grammar.md#tokens)): `peek()` · `take(text)` · `take_char()` · `take_while(f)` · `take_until(text)` · `take_line()` · `at_end()` · `start`

`push`, `pop`, and `x[i] = v` need a `var`. The other methods give back a new value.

**Declarations:** `has_attribute(name)` · `attribute(name)` (its arguments, or `none`) · `uses`

**Numbers:** `is_power_of_two(n)` · `round_up(n, multiple)` · `abs(n)` · `log2(n)`

**General:** `print(x)` shows a value while you develop. `debug(node)` prints a node as a tree and returns it.

## What helper code cannot do

- **Read files or use the network.** The same input always gives the same result, so results can be stored and builds can be repeated. `embed_file("path")` is the exception: it includes a file from your project.
- **Change trees in place.** Functions give back new nodes, so the order of checks and passes cannot cause surprises.
- **Run without end.** After 10 million steps in one call, Ling stops and shows where it was. Raise the limit with `ling build --helper-limit`.

**Next:** [Meanings](meanings.md) · [Checks](checks.md)
