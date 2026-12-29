# Checks reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

Names, types, missing match cases, unreachable code, missing returns and ownership are checked for you. A `check` adds a rule of your own, and an `analysis` works out facts that depend on the order in which code runs.

## Checks

A check is a function that receives one kind of node and reports problems:

```ling
check no_empty_loops(loop: While) {
  if loop.body.is_empty() {
    warn "this loop does nothing" at loop
      help "remove it, or put something in its body"
  }
}

check constant_names(c: Const) {
  if c.name.text != c.name.text.upper() {
    warn "constants are written in capitals" at c.name
      fix c.name with c.name.text.upper()
  }
}
```

The parameter type decides what the check runs on: a Core node, one of your constructs, a grammar case such as `Stmt.While`, a `Function`, or the whole `Program`.

Use a grammar case when the problem is about how something is written:

```ling
check one_statement_per_line(b: Stmt.Block) {
  for (a, c) in b.items.pairs() {
    if a.span.end_line == c.span.start_line { warn "put this on its own line" at c }
  }
}
```

Checks run after types are known, so `type_of(node)` works:

```ling
check float_equality(e: Eq) {
  if type_of(e.left).is_float() and constant(e.right) != some(0.0) {
    warn "comparing fractions with `==` is rarely what you want" at e
      help "test whether the difference is small instead"
  }
}

check unused_result(s: Stmt.Do) {
  if s.value is Call(Var(f), _) and lookup(f)?.has_attribute("must_use") {
    fail "the result of `{f}` must be used" at s.value
  }
}
```

`fail` stops the build after all checks have run. `warn` does not. See [diagnostics](diagnostics.md) for everything a message can contain.

Give a check a code so that programmers can turn it off:

```ling
check shadowed_loop_variable(loop: ForEach) {
  code: "W012"
  if scope_of(loop).lookup(loop.name) is some(outer) {
    warn "`{loop.name}` hides another variable" at loop.name
      note "the other one is declared here" at outer
  }
}
```

```text
$ tiny build main.tiny --allow W012
```

## Analyses

Some questions depend on every way a program can run: *does this variable always have a value here? Is this file already closed?* An `analysis` answers them by following all paths through a function.

This one finds variables that may be used before they have a value:

```ling
analysis assigned(f: Function) {
  direction: forward
  start:     f.params.map(p => p.name).to_set()      // known when the function begins
  join:      (a, b) => a.intersect(b)                // known only if true on both paths

  at Let(name, value) => if value == none { state } else { state.add(name) }
  at Assign(Var(name), _) => state.add(name)
}

check definite_assignment(f: Function) {
  let known = assigned(f)
  for use in f.find(Var) {
    if use.name.declaration is Let and not known.before(use).contains(use.name) {
      fail "`{use.name}` may not have a value yet" at use
    }
  }
}
```

```text
Error: `size` may not have a value yet
   ╭─[main.tiny:5:7]
 3 │ if ready { size = 10; }
   │    ──┬──
   │      ╰── if this is false, `size` gets no value
 5 │ print size;
   │       ──┬─
   │         ╰── used here
───╯
```

| Part | Says |
|---|---|
| `direction` | `forward` (what has happened before here) or `backward` (what will happen after here) |
| `start` | the state at the beginning (or at the end, for `backward`) |
| `join` | how to combine the states of two paths that meet |
| `at Pattern => …` | the new state after a node that matches; `state` is the old one |

A node that no `at` line matches leaves the state unchanged. Loops are repeated until nothing changes. For that to finish, `join` must only ever move in one direction; `ling check` tests this with sample states.

The result has `before(node)` and `after(node)`. Results are remembered, so calling the analysis from several checks costs nothing extra.

Backward example, used by the `dead_assignments` pass on the [optimizations page](optimizations.md#passes):

```ling
analysis live_variables(f: Function) {
  direction: backward
  start:     set()
  join:      (a, b) => a.union(b)

  at Var(x)            => state.add(x)
  at Assign(Var(x), _) => state.remove(x)
}
```

### Tracking states: files, locks, connections

```ling
enum FileState { Open, Closed, Unknown }

analysis files(f: Function) {
  direction: forward
  start:     map {}
  join:      (a, b) => a.merge(b, (x, y) => if x == y { x } else { FileState.Unknown })

  at Let(name, Call(Var("open"), _))         => state.set(name, FileState.Open)
  at Call(Get(Var(name), "close"), _)        => state.set(name, FileState.Closed)
}

check file_use(f: Function) {
  let states = files(f)
  for call in f.find(Call(Get(Var(_), "read"), _)) {
    match states.before(call).get(call.callee.object.name) {
      some(FileState.Closed)  => fail "this file is already closed" at call
      some(FileState.Unknown) => warn "this file may already be closed" at call
      _ => {}
    }
  }
}
```

### Analyses across functions

By default a call is a black box. With `calls: summary`, the analysis first works out what each function does to the state, and uses that at every call:

```ling
analysis may_block(f: Function) {
  direction: forward
  calls:     summary
  start:     false
  join:      (a, b) => a or b
  at Call(Var("sleep"), _) => true
  at Lock(_, _)            => true
}

check no_blocking_in_async(f: Function) {
  if f.async and may_block(f).at_end { fail "an async function must not block the thread" at f.name }
}
```

## Built-in analyses

| Function | Gives |
|---|---|
| `live_variables(f)` | variables that will still be read |
| `assigned(f)` | variables that certainly have a value |
| `ranges(f)` | the smallest and largest value of whole numbers |
| `aliases(f)` | which references can point to the same thing |
| `borrows(f)` | which borrows are active where; with `memory: owned` |
| `escapes(f)` | values that outlive the function |
| `reachable(f)` | code that can run at all |

Declaring one with the same name replaces it.

## Built-in checks

Each can be `off`, `warn` or `error`:

```ling
checks {
  unreachable_code: warn
  missing_return: error
  match_exhaustive: error
  unused_match_arm: warn
  uninitialized: error
  constant_condition: warn
  infinite_recursion: warn
  self_assignment: warn
  integer_overflow_in_constant: error
}
```

These are the defaults.

**Next:** [Diagnostics](diagnostics.md)
