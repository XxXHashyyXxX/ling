# Guide: Python

> This guide shows how the language fits the design. It is ahead of the implementation; see [how far this version gets](../status.md#what-that-means-for-the-language-guides).

Python's grammar is easy with [`layout: indent`](../reference/layout.md#indent-blocks-by-indentation). The work is in its many special methods, and in the size of its library.

## Settings

```ling
language Pyrite {
  files: "*.py"
}

layout {
  style: indent
  continue_with: "\\"
}
skip space
skip "#" until newline

names {
  scope: function
  assignment: declare
  unknown: runtime
  parent_order: c3
}

types {
  mode: dynamic
  operators {
    Add: "__add__" or "__radd__", Sub: "__sub__" or "__rsub__", Mul: "__mul__" or "__rmul__"
    Eq: "__eq__", Lt: "__lt__", Contains: "__contains__"
    Index: "__getitem__", Call: "__call__", Length: "__len__"
  }
}

behavior {
  memory: counted                    // or gc; `counted` closes files as soon as CPython does
  errors: exceptions { base: "BaseException" }
  overflow: grow
  division: floor
  divide_by_zero: throw
  truthiness: python
  objects: open { missing_field: "__getattr__", methods_bind: true }
  concurrency: event_loop
}

modules { style: folders, path_separator: ".", index: "__init__.py", exports: all }
```

`"__add__" or "__radd__"` tries the method of the left side, and then the other one with the sides swapped.

## Statements

```ling
rule Program = Stmt*

rule Stmt {
  Simple = items:list(Small, ";", min: 1, trailing: allow) end          => Seq(items)
  If     = "if" cond:Expr ":" then:Suite elifs:Elif* ("else" ":" otherwise:Suite)?
         => If(cond, then, elifs.reverse().fold(otherwise, (rest, e) => If(e.cond, e.body, rest)))
  While  = "while" cond:Expr ":" body:Suite ("else" ":" otherwise:Suite)?
         => While(cond, body, otherwise: otherwise)
  For    = async:"async"? "for" target:Target "in" source:Expr ":" body:Suite ("else" ":" otherwise:Suite)?
         => ForEach(target, source, body, otherwise: otherwise, async: async)
  Def    = decorators:Decorator* async:"async"? "def" name:Name "(" params:Params ")" ("->" result:Expr)? ":" body:Suite
         => decorate(name, decorators, Function(name, params, body, async: async, generator: body.contains(Yield)))
  Class  = decorators:Decorator* "class" name:Name ("(" parents:Arg,* ")")? ":" body:Suite
         => decorate(name, decorators, Class(name, body.items, parents: parents))
  Try    = "try" ":" body:Suite handlers:Except* ("else" ":" otherwise:Suite)? ("finally" ":" finally:Suite)?
         => Try(body, handlers, otherwise: otherwise, finally: finally)
  With   = async:"async"? "with" items:WithItem,+ ":" body:Suite
         => items.reverse().fold(body, (inner, i) => With(i.value, inner, name: i.name))
  Match  = soft "match" value:Expr ":" arms:indented(CaseArm)           => Match(value, arms, exhaustive: false)
}

rule Small {
  Assign = targets:(Target "=")+ value:Expr                             => assign_all(targets, value)
  Update = target:Expr op:UpdateOp value:Expr                           => Update(target, op, value)
  Return = "return" value:Expr?                                         => Return(value)
  Raise  = "raise" value:Expr? ("from" cause:Expr)?                     => Throw(value, cause: cause)
  Global = "global" names:Name,+                                        => Seq(names.map(n => Global(n)))
  Outer  = "nonlocal" names:Name,+                                      => Seq(names.map(n => Outer(n)))
  Delete = "del" targets:Expr,+                                         => Seq(targets.map(t => Delete(t)))
  Assert = "assert" cond:Expr ("," message:Expr)?                       => Assert(cond, message)
  Pass   = "pass"                                                       => Nothing()
  Break  = "break"                                                      => Break()
  Next   = "continue"                                                   => Continue()
  Value  = value:Expr
}

rule Suite {
  Block  = body:indented(Stmt)                                          => Seq(body)
  Inline = body:Stmt.Simple
}
```

`Suite` uses `Seq` rather than `Block`, because Python's `if` and `for` do not open a scope. `soft "match"` keeps `match` usable as a name.

`While` and `ForEach` accept `otherwise:` for Python's `else` on loops, which runs if there was no `break`.

A decorator is a call and an assignment:

```ling
rule Elif      = "elif" cond:Expr ":" body:Suite
rule Decorator = "@" value:Expr end                                     => value

fn decorate(name: Name, decorators: list<Node>, item: Node) -> Node {
  if decorators.is_empty() { return item }
  let wrapped = decorators.reverse().fold(Var(name), (value, d) => Call(d, [value]))
  Seq([item, Assign(Var(name), wrapped)])
}
```

## Expressions

```ling
rule Expr {
  List   = "[" items:list(Item, ",", trailing: allow) "]"               => ListLit(items)
  Comp   = "[" item:Expr clauses:Clause+ "]"                            => comprehension(ListLit([]), item, clauses)
  Gen    = "(" item:Expr clauses:Clause+ ")"                            => generator(item, clauses)
  Dict   = "{" entries:list(Pair, ",", trailing: allow) "}"             => MapLit(entries)
  Set    = "{" items:list(Item, ",", min: 1, trailing: allow) "}"       => SetLit(items)
  Tuple  = "(" items:TupleItems? ")"                                    => TupleLit(items ?? [])
  Choose = yes:Expr "if" cond:Expr "else" no:Expr                       => If(cond, yes, no)
  Lambda = "lambda" params:Params ":" body:Expr                         => Lambda(params, body)
  Walrus = name:Name ":=" value:Expr                                    => Seq([Assign(Var(name), value), Var(name)])
  Slice  = object:Expr "[" from:Expr? ":" to:Expr? (":" step:Expr?)? "]" => Slice(object, from, to, step)
  Await  = "await" value:Expr                                           => Await(value)
  Yield  = "yield" value:Expr?                                          => Yield(value)

  operators {
    right  Walrus
    right  Lambda
    right  Choose
    left   "or"
    left   "and"
    prefix "not"
    chain  "<", "<=", ">", ">=", "==", "!=", "is" => Same, "in" => (x, xs) => Contains(xs, x),
           "is" "not" => (a, b) => Not(Same(a, b)), "not" "in" => (x, xs) => Not(Contains(xs, x))
    left   "|"
    left   "^"
    left   "&"
    left   "<<", ">>"
    left   "+", "-"
    left   "*", "/" => TrueDiv, "//" => FloorDiv, "%" => Mod, "@" => MatMul
    prefix "-", "+", "~"
    right  "**"
    prefix Await
  }
}
```

`chain` gives `0 <= x < 10` its Python meaning. `/` always gives a float in Python, which takes a small construct:

```ling
construct TrueDiv(left: Node, right: Node) {
  lower { Div(Cast(left, f64), Cast(right, f64)) }
}
```

For dynamic values, `Cast` looks for `__truediv__` first, if you add `TrueDiv: "__truediv__" or "__rtruediv__"` to `operators`.

Comprehensions of any depth:

```ling
rule Clause {
  For = async:"async"? "for" target:Target "in" source:Expr
  If  = "if" cond:Expr
}

fn comprehension(empty: Node, item: Node, clauses: list<Clause>) -> Node {
  let out  = fresh("out")
  let body = clauses.reverse().fold(Append(Var(out), item), (inner, c) => match c {
    Clause.For => ForEach(c.target, c.source, inner)
    Clause.If  => If(c.cond, inner)
  })
  Call(Lambda([], Block([Let(out, empty), body], Var(out))), [])
}
```

Python runs a comprehension in its own scope. That is why the result is a `Lambda` that is called at once; the call disappears when compiled.

## f-strings

```ling
tight rule FString = ("f\"" | "F\"") parts:FPart* "\""                  => Interpolate(parts)
tight rule FPart {
  Brace = "{{"                                                          => TextLit("\{")
  Close = "}}"                                                          => TextLit("\}")
  Hole  = "{" value:Expr show:"="? ("!" conv:letter)? (":" format:FPart*)? "}"
        => FormatValue(value, conv, format)
  Text  = text:FText                                                    => TextLit(text)
}
```

A format can contain holes, as in `f"{x:{width}}"`; `FPart` refers to itself. `FormatValue` calls `__format__`.

## Type hints

Python's type hints have no effect while running. To check them, use `mode: gradual` with `check_boundaries: false`; to use them for speed, `check_boundaries: true`. With hints on a function, the second one gives machine code like C:

```python
def dot(a: list[float], b: list[float]) -> float:
    total = 0.0
    for i in range(len(a)):
        total += a[i] * b[i]
    return total
```

## Optimizations

```ling
optimize python {
  stage: early
  `sum([$e for $x in $xs])`       => `sum($e for $x in $xs)`                    // no need for a list
  `$x in [$items...]`             => `$x in {$items,...}`      when items.length > 8 and items.all(i => constant(i) is some(_))
  `"".join([$e for $x in $xs])`   => `"".join($e for $x in $xs)`
}
```

The calls match only if `sum` is certainly the built-in function. In a dynamic language, Ling guards this with one test when the module is loaded.

## What is left

| Not covered | Comment |
|---|---|
| packages with C code (NumPy and others) | they use CPython's internal memory layout |
| the standard library | pure Python modules can be compiled; the C ones have to be written again |
| `exec`, changing running functions, `sys._getframe` | `eval: on` covers the first |
| metaclasses and descriptors in full | `type`, `property`, `classmethod` and `__init_subclass__` cover most uses |
| identical timing of `__del__` | close with `memory: counted`, not guaranteed |

**See also:** [Layout](../reference/layout.md) · [Objects](../reference/behavior.md#objects)
