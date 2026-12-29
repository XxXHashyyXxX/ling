# Testing reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

Tests go in the same files as the language, or in files of their own. Run them with `ling test`.

```ling
test "adds numbers" {
  run `print 1 + 2;` prints "3"
}

test "unknown names are reported" {
  reject `print x;` with "there is no `x` here"
}
```

```console
$ ling test
ok   adds numbers
ok   unknown names are reported
2 passed
```

Programs in tests are [quotes](meanings.md#3-write-it-in-your-own-language) in your own language. They are read as a whole program unless you name another rule. Use `"""` text instead if the program is not valid syntax, which some `reject` tests need.

## Everything you can test

| Write | Passes if |
|---|---|
| `` run `…` prints "…" `` | the output is exactly this; one line break at the end is ignored |
| `` run `…` with input "…" prints "…" `` | the same, with something to read |
| `` run `…` exits 3 `` | the exit status is 3 |
| `` run `…` stops with "…" `` | the program stops with a message containing this |
| `` accept `…` `` | it compiles without errors |
| `` reject `…` with "…" `` | it does not compile, and a message contains this |
| `` reject `…` at 2:5 `` | an error is reported at line 2, column 5 |
| `` warns `…` with "…" `` | it compiles with this warning |
| `` parse `…` like `…` `` | both sides are read the same way |
| `` parse `…` as Stmt.Let `` | it is read as this case |
| `` type `…` is Int `` | the expression has this type |
| `` optimize `…` into `…` `` | the optimizer turns one into the other |
| `` format `…` into `…` `` | *(planned)* the formatter gives this |
| `expect condition` | the helper expression is true |

## Examples

**Operators**

```ling
test "precedence" {
  parse `1 + 2 * 3`   like `1 + (2 * 3)`
  parse `1 - 2 - 3`   like `(1 - 2) - 3`
  parse `-a.b`        like `-(a.b)`
}
```

**Longer programs**

```ling
test "factorial" {
  run `
    fn fact(n) {
      if n < 2 { return 1; }
      return n * fact(n - 1);
    }
    print fact(10);
  ` prints "3628800"
}
```

**Several lines of output**

```ling
test "counting" {
  run `
    let i = 0;
    while i < 3 { print i; i = i + 1; }
  ` prints """
    0
    1
    2
  """
}
```

**Errors while running**

```ling
test "bounds are checked" {
  run `let xs = [1, 2]; print xs[5];` stops with "index 5 is outside"
}
```

**Syntax errors.** The program is text, because it cannot be read as a quote:

```ling
test "missing bracket" {
  reject """
    print (1 + 2;
  """ with "expected `)`"
}
```

**Types**

```ling
test "inference" {
  type `[1, 2, 3]`     is [Int]
  type `|x| x + 1`     is (Int) -> Int
}
```

The type is written in your language's own type syntax, or as a [type node](core.md#type-nodes) if it has none.

**Helper functions**

```ling
test "powers of two" {
  expect is_power_of_two(64)
  expect not is_power_of_two(12)
  expect is_power_of_two(1)
}
```

**Tables of cases**

```ling
test "arithmetic" for (source, answer) in [
  ("7 / 2",  "3"),
  ("7 % 2",  "1"),
  ("-7 / 2", "-3"),
] {
  run "print {source};" prints answer
}
```

## Test files

For larger tests, put programs in a folder, with the expected output next to each:

```text
tests/
  hello.tiny
  hello.out          expected output
  bad_types.tiny
  bad_types.err      expected error messages
```

```ling
test files "tests/*.tiny"
```

`ling test --update` writes the current results to the `.out` and `.err` files. Look at the difference before you commit it.

## Finding problems you did not think of

*These commands are planned; they do not work yet.*

| Command | Does |
|---|---|
| `ling test --fuzz 60s` | generates programs from your grammar and looks for crashes, for programs that change meaning when formatted, and for differences between `-O0` and `-O3` |
| `ling test --rules` | tries both sides of every [rewrite rule](optimizations.md#is-my-rule-correct) with random values |
| `ling test --coverage` | lists grammar cases, checks and rules that no test uses |
| `ling test --compare "node {file}"` | runs each test program with another implementation too, and compares the output |

`--fuzz` makes failing programs as small as possible and prints them as a `test` that you can paste into your file.

The last one is the most useful when you implement an existing language: `--compare "python3 {file}"`, `--compare "cc {file} -o t && ./t"`.

**Next:** [Tools](tools.md)
