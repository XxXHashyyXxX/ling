# Behavior reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

The `behavior` block sets how programs behave while they run: memory, errors, evaluation order, number overflow, threads. Each setting has a safe default, so a first language does not need this block.

```ling
behavior {
  memory: gc
  overflow: trap
  errors: exceptions
}
```

## All settings

| Setting | Default | Other values |
|---|---|---|
| [`memory`](#memory) | `gc` | `counted`, `owned`, `manual`, `arena` |
| [`errors`](#errors) | `traps` | `exceptions`, `results` |
| [`evaluation`](#evaluation) | `strict` | `lazy` |
| `argument_order` | `left_to_right` | `right_to_left`, `any` |
| [`overflow`](#numbers) | `trap` | `wrap`, `saturate`, `grow`, `undefined` |
| `division` | `truncate` | `floor` |
| `divide_by_zero` | `trap` | `throw`, `undefined` |
| `float_math` | `exact` | `fast` |
| `bounds` | `checked` | `unchecked` |
| [`truthiness`](#equality-and-truthiness) | `strict` | `c`, `python`, `javascript`, or a function |
| `equality` | `value` | `identity`, or a function |
| `strings` | `utf8` | `utf16`, `bytes` |
| `uninitialized` | `forbid` | `zero`, `undefined` |
| `tail_calls` | `allow` | `always` |
| [`concurrency`](#concurrency) | `threads` | `none`, `event_loop`, `green` |
| [`objects`](#objects) | `fixed` | `open`, `prototypes` |
| `entry` | `top_level` | the name of a function, such as `"main"`, or a helper function that finds it |
| `pure` | `false` | `true`: functions have no side effects, as in Haskell; `pure(x)` is then always true |
| `static_steps` | `10_000_000` | the limit for [compile-time evaluation](macros.md#compile-time-evaluation) |
| [`eval`](#running-code-from-text) | `off` | `on` |

## Memory

| Value | How memory is released | Programmer writes | Like |
|---|---|---|---|
| `gc` | a tracing garbage collector | nothing | Java, JavaScript, Haskell, Go |
| `counted` | reference counts, with a cycle collector | nothing | Swift, CPython |
| `owned` | when the single owner ends, checked by the compiler | moves and borrows | Rust |
| `manual` | when the program says so | `Alloc`, `Free`, destructors | C, C++ |
| `arena` | all at once at the end of a region | nothing | compilers, short scripts |

### `gc`

```ling
behavior {
  memory: gc {
    collector: generational     // generational (default), or simple
    pause_target: "5ms"
    finalizers: false
  }
}
```

Objects that never leave a function are placed on the stack.

### `counted`

```ling
behavior {
  memory: counted {
    cycles: collect             // collect (default), or leak
    atomic: auto                // auto uses atomic counts only for values shared between threads
  }
}
```

Counts that cancel out are removed at compile time. Weak references are the library type `weak<T>`.

### `owned`

```ling
behavior {
  memory: owned {
    copy: "Copy"                // types with this interface are copied instead of moved
    drop: "Drop"                // this interface's method runs at the end of a value's life
    borrow_check: flow          // flow (default) or scope
  }
}
rule Expr {
  Share  = "&" value:Expr           => Borrow(value)
  Change = "&" "mut" value:Expr     => Borrow(value, mutable: true)
}
```

You get the full set of ownership rules: a moved value cannot be used, there is either one mutable borrow or any number of shared ones, and no borrow outlives its owner.

```text
Error: `names` was moved and cannot be used any more
   ╭─[main.own:4:7]
 2 │ let names = ["Ada", "Alan"];
   │     ──┬──
   │       ╰── declared here; lists are moved, not copied
 3 │ save(names);
   │      ──┬──
   │        ╰── moved here
 4 │ print(names);
   │       ──┬──
   │         ╰── used here
───╯
  help: pass a borrow instead: save(&names)
```

### `manual`

```ling
behavior {
  memory: manual {
    destructors: scope          // scope: run destructors at the end of the scope, as in C++
  }
}
rule Expr {
  New = "new" type:Type "(" args:Expr,* ")"     => New(type, args, in: heap)
}
rule Stmt {
  Delete = "delete" value:Expr ";"              => Seq([Drop(Deref(value)), Free(value)])
}
```

Building with `--sanitize` finds leaks, use after free and out-of-range access while the program runs.

### `arena`

```ling
behavior { memory: arena }

rule Stmt {
  Region = "region" body:Block                  => Region(body)
}
construct Region(body: Node) {
  lower { With(Call(Var("arena_open"), []), body) }
}
```

Without regions, everything is released when the program ends.

## Errors

| Value | `Throw` | `Try` / `Catch` | `Propagate` |
|---|---|---|---|
| `traps` | not allowed | not allowed | works on `option` and `result` |
| `results` | returns an error value to the caller | matches on the result | works |
| `exceptions` | unwinds the stack | catches | throws again |

```ling
behavior {
  errors: exceptions {
    checked: false              // true, or a function that says which types: must be declared, as in Java
    base: "Exception"           // only this type and its children can be thrown
    stack_traces: true
    cost: zero_when_unused      // unwinding tables (default), or `returns`
  }
}
```

`cost: returns` compiles exceptions to ordinary return values. It is slower without errors and faster with them, and works where unwinding does not, such as on small devices.

`Panic`, failed `Assert`, and traps stop the program with a message and a stack trace. Exit status is 101.

```text
Error while running: index 5 is outside a list of 3 items
  at item   main.tiny:4:9
  at main   main.tiny:8:1
```

## Evaluation

```ling
behavior { evaluation: lazy }
```

With `lazy`, arguments and `let` values are computed when they are first needed, and at most once. Ling looks for values that are certainly needed and computes those straight away, so much of the cost disappears. In a strict language, use `Thunk` and `Force` for single values:

```ling
rule Expr {
  Lazy  = "lazy" value:Expr      => Thunk(value)
  Force = "force" value:Expr     => Force(value)
}
```

`argument_order: any` lets the compiler choose, as in C, and enables a warning when the order could change the result.

`tail_calls: always` guarantees that a call in last position uses no extra stack. Functional languages without loops need this.

## Numbers

What happens when a result does not fit:

| Value | `200 + 100` in `u8` | Like |
|---|---|---|
| `trap` | stops the program | Swift, Rust in debug builds |
| `wrap` | 44 | Java |
| `saturate` | 255 | signal processing |
| `grow` | 300 (becomes a `bigint`) | Python |
| `undefined` | anything; the optimizer assumes it cannot happen | C, C++ signed numbers |

It can differ per type, and for one operation:

```ling
behavior {
  overflow: undefined
  overflow(unsigned): wrap
}
rule Expr {
  operators { left "&+" => (a, b) => Add(a, b, overflow: wrap) }
}
```

`division: truncate` makes `-7 / 2` equal `-3`; `floor` makes it `-4`. The operator `%` follows: with `floor`, `-7 % 3` is `2` and not `-1`. `float_math: fast` allows reordering of float operations, which can change the last digits of results.

## Equality and truthiness

`truthiness` says which values can be used as a condition:

| Value | Counts as false |
|---|---|
| `strict` | only `false`; other types are a compile error |
| `c` | zero and null |
| `python` | zero, empty text, empty collections, `None` |
| `javascript` | `false`, `0`, `NaN`, `""`, `null`, `undefined` |

Or write your own:

```ling
behavior {
  truthiness: ruby_truth
  equality: loose_equal
}

fn ruby_truth(value: Node) -> Node = Not(Or(IsNil(value), Eq(value, BoolLit(false))))

fn loose_equal(a: Node, b: Node) -> Node =
  if type_of(a) == type_of(b) { Core.Eq(a, b) } else { Call(Var("loose_equals"), [a, b]) }
```

The functions run in the compiler and give the code for the test.

## Concurrency

| Value | `Spawn` starts | `Await` | Like |
|---|---|---|---|
| `threads` | an operating system thread | waits for a task on a thread pool | Java, C++, Rust |
| `event_loop` | a task on the same thread | returns to the loop | JavaScript, Python asyncio |
| `green` | a light task; many share a few threads | not needed: blocking calls switch tasks | Go, Haskell |
| `none` | not allowed | not allowed | |

```ling
behavior { concurrency: green }

rule Stmt {
  Go   = "go" call:Expr ";"                          => Spawn(call)
  Send = channel:Expr "<-" value:Expr ";"            => Send(channel, value)
}
rule Expr {
  Receive = "<-" channel:Expr                        => Receive(channel)
}
```

`event_loop { microtasks: true }` runs waiting promise callbacks before timers and input, as JavaScript requires.

To have the compiler reject values that are not safe to share between threads, name the interfaces that mark safe ones: `share_check: "Send", "Sync"`.

## Objects

| Value | Meaning | Like |
|---|---|---|
| `fixed` | fields are known at compile time; access is a memory offset | Java, C++, Rust |
| `open` | classes, but fields can be added while running | Python, Ruby |
| `prototypes` | no classes needed; an object can have another as its prototype | JavaScript |

`open` and `prototypes` use hidden shapes and inline caches: objects built the same way share a layout, and each place that reads a field remembers where it found it last time.

`Get` can be given extra steps for languages with special methods:

```ling
behavior {
  objects: open {
    missing_field: "__getattr__"
    methods_bind: true          // `f = obj.method` remembers obj
  }
}
```

For C++ and C, choose the exact memory layout:

```ling
behavior {
  objects: fixed {
    abi: itanium                // c, itanium, msvc, or ling (default; may reorder fields)
  }
}
```

## Running code from text

`eval: on` includes the compiler in the finished program, so that `eval("1 + 2")` and code loading at run time work. Programs become larger. The library function is `ling.eval(text)`; connect it in the [`library` block](modules.md#the-library-block).

## One program, several behaviors

A setting can depend on a compiler option:

```ling
option release: bool = false

behavior {
  overflow: if release { wrap } else { trap }
}
```

`tiny build main.tiny --release` sets it. See [options](language-files.md#compiler-options).

**Next:** [Optimizations](optimizations.md)
