# Diagnostics reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

Compilers built with Ling explain mistakes well from the start: every Core node has its own messages, and all messages show the source code. This page explains how to write your own and how to change the built-in ones.

## Reporting a problem

```ling
fail "message" at node      // an error
warn "message" at node      // a warning
info "message" at node      // information only
```

`node` is anything with a source position: a syntax node, a Core node, a name, a type written in the program, or a span such as `a.span.to(b.span)`. Without `at`, the message points to the node being worked on.

Lines indented below add detail:

```ling
check argument_count(c: Call) {
  let f = c.callee.declaration
  if f is Function and c.args.length != f.params.length {
    fail "`{f.name}` takes {f.params.length} arguments, but this call has {c.args.length}" at c
      note "declared here" at f.name
      help "separate arguments with commas"
      code "E0061"
  }
}
```

```text
Error[E0061]: `area` takes 2 arguments, but this call has 1
   ╭─[main.tiny:5:7]
 1 │ fn area(w, h) { return w * h; }
   │    ──┬─
   │      ╰── declared here
 5 │ print area(3);
   │       ───┬───
   │          ╰── here
───╯
  help: separate arguments with commas
```

| Line | Adds |
|---|---|
| `note "…" at node` | another place in the source; can be repeated |
| `help "…"` | advice |
| `fix node with "text"` | a correction that editors can apply and `--fix` applies |
| `code "E0061"` | a code, for `tiny explain E0061` and for turning warnings off |
| `label "…"` | the text next to the main position (default: `here`) |

`fail` is an expression of type `never`, so it can be used where a value is expected:

```ling
let size = constant(n) ?? fail "the size must be a constant" at n
```

After a `fail` in the `type` part of a construct, the construct gets an *error type* that is compatible with everything. One mistake therefore does not cause a series of others.

## Fixes

```ling
rule Stmt {
  avoid WrongEquals = "if" name:Name sign:"=" value:Expr then:Block
    => fail "`=` changes a variable; use `==` to compare" at sign
         fix sign with "=="
}
```

An editor shows the fix as a button, and `tiny check main.tiny --fix` applies it.

Several choices are offered as a menu in the editor:

```ling
fail "this value can be empty" at x
  fix x with "{x.source} ?? 0"   label "use 0 when empty"
  fix x with "{x.source}!"       label "stop the program when empty"
```

`x.source` is the text as the programmer wrote it.

## Did you mean…?

```ling
let hint = similar(name).first()
fail "there is no `{name}` here" at name
  help if hint is some(h) { "did you mean `{h}`?" } else { none }
```

A `note`, `help` or `fix` whose value is `none` is left out. The built-in message for unknown names does this already.

## Long explanations

```ling
explain "E0061" """
  A function was called with the wrong number of arguments.

  Wrong:
      fn area(w, h) { return w * h; }
      print area(3);

  Right:
      print area(3, 4);
"""
```

`tiny explain E0061` prints it, and editors link to it.

## Changing built-in messages

Every built-in message has a name. `ling explain --list` shows them all with their values:

```ling
messages {
  types.mismatch(expected, found)  = "expected {expected}, but this is {found}"
  names.unknown(name)              = "I don't know what `{name}` is"
  syntax.expected(options, found)  = "expected {options.join(" or ")}, but found {found}"
}
```

For translations, add a language. The programmer's system language is used if it is available, or `--lang`:

```ling
messages "pl" {
  names.unknown(name) = "nie znam nazwy `{name}`"
}
```

## Names of your syntax in messages

Messages mention rules by name: "expected an expression". By default, the rule name is split into words. Set a better one:

```ling
rule Expr "an expression" {
  …
}
rule Stmt.Fn "a function declaration"
```

## How messages look

```ling
diagnostics {
  max_errors: 20
  warnings: on              // on, off, or as_errors
  color: auto
  context_lines: 1
}
```

Every compiler you build also accepts `--messages json` for tools, and `--messages short` for one line per message.

**Next:** [Testing](testing.md)
