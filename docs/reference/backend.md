# Backend reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

Ling translates Core to LLVM IR, and LLVM makes machine code. This page is for choosing targets and for reaching LLVM directly. Many languages need nothing from it.

## The path of a program

```text
source ─► tokens ─► tree ─► names ─► types ─► Core ─► your optimizations ─► LLVM IR ─► machine code
          └── grammar ──┘   └names┘  └types┘  └ meanings ┘                  └────── LLVM ─────┘
```

`ling show` prints every stage; see [tools](tools.md#ling-show).

## The `target` block

```ling
target {
  output: executable               // or library, shared_library, object, check_only, source("js")
  triple: host                     // or "aarch64-apple-darwin", "wasm32-wasi", …
  cpu: "generic"                   // or "native"
  link: "m", "pthread"
  optimize: 2
}
```

`check_only` stops after the checks. `source("js")` prints the program as source text again, without the syntax that `format js { leave_out: … }` lists; this is how [TypeScript](../languages/typescript.md#only-checking) becomes JavaScript.

Each can be set for one build on the command line: `tiny build app.tiny --target x86_64-pc-windows-msvc`.

| Family | Notes |
|---|---|
| Linux, macOS, Windows, BSD on x86-64 and ARM64 | everything on these pages |
| WebAssembly | no threads or `eval` by default |
| RISC-V and other LLVM targets | code generation; the garbage collector scans the stack conservatively |
| Devices without an operating system | set `runtime: none`; needs `memory: manual`, `owned` or `arena`, and `errors: traps` or `results` |

Building for another system needs that system's libraries. Name the folder with `--sysroot`.

## How Core becomes LLVM IR

| Core | LLVM |
|---|---|
| variables | registers where possible, otherwise stack slots |
| `Struct` | an LLVM struct, with fields in the order of the chosen `abi` |
| `Enum` | a tag and enough space for the largest variant; the tag is hidden in unused bits where possible |
| `Class` | a struct with a pointer to a method table |
| `Lambda` | a function and a struct with captured values |
| `Match` | `switch` and branches |
| `Throw`, `Catch` | `invoke` and `landingpad`, or `catchpad` on Windows |
| `Await`, `Yield` | a state machine |
| `gc` memory | stack maps, so that the collector can find and move objects |
| `overflow: trap` | `llvm.sadd.with.overflow` and a branch |
| `overflow: undefined` | `add nsw` |

Facts that Core knows and LLVM cannot find out are passed on: that two references do not overlap, that a pointer is never empty, that a function has no side effects, how large a value can be.

## Going below Core

Use these in the `lower` part of a [construct](meanings.md#writing-your-own-construct), from the least to the most drastic.

**An LLVM intrinsic**

```ling
construct CountBits(value: Node) {
  type  { infer(value) }
  lower { Intrinsic("llvm.ctpop", [value], type_of(value)) }
}
```

Names starting with `ling.` are part of the runtime: `ling.type_name`, `ling.gc_collect`, `ling.stack_trace`, `ling.shape_of`.

**LLVM IR**

```ling
construct AddWithCarry(a: Node, b: Node, carry: Node) {
  type { check(a, u64); check(b, u64); check(carry, bool); u64 }
  lower {
    LlvmIR("""
      %c = zext i1 %2 to i64
      %s = add i64 %0, %1
      %r = add i64 %s, %c
      ret i64 %r
    """, [a, b, carry], u64)
  }
}
```

`%0`, `%1` … are the arguments. The text is checked by LLVM when you run `ling check`.

**Assembly**

```ling
construct ReadCycles() {
  type  { u64 }
  lower {
    match setting("arch") {
      "x86_64"  => InlineAsm("rdtsc; shl rdx, 32; or rax, rdx", outputs: map { "rax": u64 }, clobbers: ["rdx"])
      "aarch64" => InlineAsm("mrs {out}, cntvct_el0", outputs: map { "out": u64 })
      other     => fail "reading the cycle counter is not supported on {other}"
    }
  }
}
```

In assembly text, `{out}` is replaced by the register.

## Vectors

`simd<T, n>` is a normal type with the usual operators:

```ling
types {
  type Float4 = simd<f32, 4>
}
library {
  fn dot(a: Float4, b: Float4) -> Float = Intrinsic("llvm.vector.reduce.fadd", [FloatLit(0.0), Mul(a, b)], f32)
}
```

## Attributes on functions

```ling
rule Item {
  Fn = attributes:Attr* "fn" name:Name "(" params:Param,* ")" body:Block
     => Function(name, params, body, attributes: attributes)
}
rule Attr = "@" name:Name                 => Attribute(name)
```

These names are passed to LLVM: `inline`, `never_inline`, `cold`, `hot`, `pure`, `no_return`, `naked`, `section`, `align`, `target_feature`. Others are available to your own checks and passes.

## Running in memory

`tiny run`, `tiny repl` and [`eval`](behavior.md#running-code-from-text) compile in memory and start the program directly. In `dynamic` mode, functions that run often are compiled again for the types they have been called with. If other types turn up later, the program goes back to the general version. `target { jit: simple }` turns this off.

## LLVM optimizations

```ling
target {
  llvm_passes: "default<O2>"          // the text accepted by `opt -passes`
  fast_math: false
}
```

Use `pipeline { off llvm.… }` to switch off a single one; see [running order](optimizations.md#running-order).

**Next:** [Syntax summary](syntax.md)
