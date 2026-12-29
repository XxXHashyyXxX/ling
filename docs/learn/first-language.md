# Your first language, in under an hour

You will make **Tiny**: a language with variables, arithmetic, conditions, loops, functions and lists, and a real compiler for it. You need some experience with programming, in any language. You do not need to know anything about compilers.

| Step | You add | Minutes |
|---|---|---|
| [1](#step-1-print-a-number) | printing a number | 5 |
| [2](#step-2-arithmetic) | arithmetic | 5 |
| [3](#step-3-variables) | variables | 5 |
| [4](#step-4-decisions-and-loops) | `if` and `while` | 5 |
| [5](#step-5-functions) | functions | 10 |
| [6](#step-6-text-and-lists) | text and lists | 5 |
| [7](#step-7-something-of-your-own) | syntax that no other language has | 5 |
| [8](#step-8-tests) | tests | 5 |
| [9](#step-9-an-optimization) | an optimization | 5 |
| [10](#step-10-share-it) | a compiler to give away | 5 |

If you get stuck, compare your file with [the complete language](#the-complete-language) at the end.

## Step 1: Print a number

```console
$ ling new tiny
$ cd tiny
```

Open `tiny.ling` and replace everything with:

```ling
language Tiny

rule Program = Stmt*

rule Stmt {
  Print = "print" value:Expr ";"     => Print(value)
}

rule Expr {
  Int = value:Integer                => IntLit(value)
}
```

In words:

- A `Program` is any number of statements. The `*` means "any number of".
- A statement can be the word `print`, then an expression, then a semicolon.
- `value:Expr` means "an `Expr` goes here, and I will call it `value`".
- After `=>` is what it means: print that value.
- An expression can be a whole number. `Integer` is built in.

`Print` and `IntLit` after the arrow are [Core nodes](../reference/core.md), things that Ling knows how to do.

Put this in `test.tiny`:

```text
print 42;
```

```console
$ ling run test.tiny
42
```

You have written a compiler. It has already created machine code.

## Step 2: Arithmetic

Replace the `Expr` rule:

```ling
rule Expr {
  Int   = value:Integer              => IntLit(value)
  Group = "(" inner:Expr ")"         => inner

  operators {
    left   "==", "!=", "<", "<=", ">", ">="
    left   "+", "-"
    left   "*", "/", "%"
    prefix "-"
  }
}
```

The table lists operators from loosest to tightest. `*` is below `+`, so it binds tighter, and `1 + 2 * 3` is 7, not 9. `left` means that `10 - 3 - 2` is `(10 - 3) - 2`.

You did not have to say what `+` means. Ling knows the common symbols.

```text
print 1 + 2 * 3;
print (1 + 2) * 3;
print -4 + 10;
print 3 < 5;
```

```console
$ ling run test.tiny
7
9
6
true
```

To see how a program was read:

```console
$ ling show tree test.tiny
Program
├─ Stmt.Print
│  └─ value: Expr +
│     ├─ left:  Expr.Int 1
│     └─ right: Expr *
│        ├─ left:  Expr.Int 2
│        └─ right: Expr.Int 3
…
```

## Step 3: Variables

Add two cases to `Stmt`:

```ling
rule Stmt {
  Let   = "let" name:Name "=" value:Expr ";"     => Let(name, value)
  Set   = target:Expr "=" value:Expr ";"         => Assign(target, value)
  Print = "print" value:Expr ";"                 => Print(value)
}
```

And one to `Expr`:

```ling
Var = name:Name                                  => Var(name)
```

```text
let price = 20;
let count = 3;
count = count + 1;
print price * count;
```

```console
$ ling run test.tiny
80
```

Now make a mistake on purpose. Change the last line to `print price * cuont;`

```text
Error: there is no `cuont` here
   ╭─[test.tiny:4:15]
 4 │ print price * cuont;
   │               ──┬──
   │                 ╰── not declared
───╯
  help: did you mean `count`?
```

You did not write that message. `Let` declares a name and `Var` uses one, so Ling can check that they fit together.

## Step 4: Decisions and loops

```ling
rule Stmt {
  Let   = "let" name:Name "=" value:Expr ";"     => Let(name, value)
  Set   = target:Expr "=" value:Expr ";"         => Assign(target, value)
  Print = "print" value:Expr ";"                 => Print(value)
  If    = "if" cond:Expr then:Block ("else" otherwise:(Block | Stmt.If))?
        => If(cond, then, otherwise)
  While = "while" cond:Expr body:Block           => While(cond, body)
}

rule Block = "{" body:Stmt* "}"                  => Block(body)
```

New here:

- `( … )?` means that the part in brackets can be left out. If there is no `else`, `otherwise` is empty, and `If` accepts that.
- `Block | Stmt.If` means "a block, or another `if`". That gives you `else if`.
- `otherwise` is not called `else`, because `else` is one of Ling's few [reserved words](../reference/syntax.md#reserved-words).

```text
let n = 1;
while n <= 15 {
  if n % 15 == 0 { print 0 - 15; }
  else if n % 5 == 0 { print 0 - 5; }
  else if n % 3 == 0 { print 0 - 3; }
  else { print n; }
  n = n + 1;
}
```

This is FizzBuzz with numbers, because there is no text yet. It prints `1`, `2`, `-3`, `4`, `-5` and so on.

## Step 5: Functions

Add to `Stmt`:

```ling
Fn     = "fn" name:Name "(" params:Param,* ")" body:Block    => Function(name, params, body)
Return = "return" value:Expr? ";"                            => Return(value)
Do     = value:Expr ";"
```

Add to `Expr`:

```ling
Call = callee:Expr "(" args:Expr,* ")"                       => Call(callee, args)
```

And a new rule:

```ling
rule Param = name:Name                                       => Param(name)
```

`Param,*` means "any number of `Param`, with commas between them". `Do` lets you call a function without using its result. It has no `=>`, because it means the same as its only part.

```text
fn fib(n) {
  if n < 2 { return n; }
  return fib(n - 1) + fib(n - 2);
}

print fib(30);
```

```console
$ ling run test.tiny
832040
```

Local variables, recursion and the order of declarations all work. Ling has also worked out the types: ask it with `ling show types test.tiny`, and it says `fib: (Int) -> Int`. Try `print fib(1 == 1);`:

```text
Error: expected Int, but this is Bool
   ╭─[test.tiny:6:11]
 1 │ fn fib(n) {
   │        ┬
   │        ╰── `n` is an Int, because it is compared with 2
 6 │ print fib(1 == 1);
   │           ───┬──
   │              ╰── this is Bool
───╯
```

## Step 6: Text and lists

Add to `Expr`:

```ling
True  = "true"                                   => BoolLit(true)
False = "false"                                  => BoolLit(false)
Text  = value:String                             => TextLit(value)
List  = "[" items:Expr,* "]"                     => ListLit(items)
Index = object:Expr "[" index:Expr "]"           => Index(object, index)
```

And to `Stmt`:

```ling
For   = "for" name:Name "in" source:Expr body:Block          => ForEach(name, source, body)
```

Give programs a few functions to work with. This goes anywhere at the top level:

```ling
library {
  fn length(xs: list<T>) -> Int   = Length(xs)
  fn append(xs: list<T>, x: T)    = Append(xs, x)
}
```

```text
let names = ["Ada", "Alan", "Grace"];
append(names, "Edsger");

for name in names {
  print "Hello " + name;
}
print length(names);
```

```console
$ ling run test.tiny
Hello Ada
Hello Alan
Hello Grace
Hello Edsger
4
```

`+` already joins text. `names[9]` stops the program with a clear message, and unused lists are cleaned up by a garbage collector. Both are [defaults that you can change](../reference/behavior.md).

## Step 7: Something of your own

So far Tiny looks like many other languages. Add something that does not exist elsewhere:

```ling
Unless = "unless" cond:Expr body:Block           => `if ($cond) == false $body`
Repeat = "repeat" count:Expr body:Block          => `{
                                                       let i = 0;
                                                       while i < $count { $body i = i + 1; }
                                                     }`
Nested = body:Block
```

These three cases go in `Stmt`. `Nested` allows a block on its own as a statement, which `Repeat` uses.

The text between backticks is **Tiny code**. You explain new syntax with syntax that you already have, and `$cond` and `$body` are the parts that were matched.

```text
let i = 100;
repeat 3 { print i; }
```

```console
$ ling run test.tiny
100
100
100
```

There are two variables called `i` here, one from the program and one from your definition. Ling keeps them apart.

## Step 8: Tests

Add these to `tiny.ling`:

```ling
test "arithmetic" {
  run `print 1 + 2 * 3;` prints "7"
  parse `10 - 3 - 2` like `(10 - 3) - 2`
}

test "repeat keeps variables apart" {
  run `let i = 100; repeat 2 { print i; }` prints """
    100
    100
  """
}

test "mistakes are found" {
  reject `print x;`       with "there is no `x` here"
  reject `print 1 + "a";` with "cannot add Int and Text"
}
```

```console
$ ling test
ok   arithmetic
ok   repeat keeps variables apart
ok   mistakes are found
3 passed
```

Then let Ling look for problems in the grammar:

```console
$ ling check
tiny.ling: no problems found
```

## Step 9: An optimization

The usual optimizations are built in: `2 * 3` is calculated while compiling, unused code disappears, small functions are inserted where they are called. You only write the ones that depend on knowledge about *your* language.

Suppose you add a `reverse` function to Tiny's library. Reversing twice does nothing, and Ling cannot know that:

```ling
library {
  include std.runtime.collections        // reverse, sort, …
}

optimize lists {
  `reverse(reverse($xs))`  => `$xs`
  `length(reverse($xs))`   => `length($xs)`
}
```

The rules are written in Tiny. `$xs` stands for any expression.

```console
$ echo 'print length(reverse([1, 2, 3]));' > test.tiny
$ ling trace test.tiny
test.tiny:1:7  lists line 2   length(reverse([1, 2, 3]))  =>  length([1, 2, 3])
```

## Step 10: Share it

```console
$ ling build
Built ./tiny (tiny 0.1.0)
$ ./tiny build test.tiny -o test
$ ./test
3
```

`tiny` is a complete compiler in one file. It also has a formatter (`tiny fmt`), an interactive mode (`tiny repl`) and support for editors:

```console
$ ling editor vscode
Wrote tiny-vscode/. Install it with: code --install-extension tiny-vscode/tiny.vsix
```

You now have colors, error messages while typing, completion, and "go to definition" for a language that did not exist an hour ago.

## The complete language

```ling
language Tiny

rule Program = Stmt*

rule Stmt {
  Let    = "let" name:Name "=" value:Expr ";"                => Let(name, value)
  Set    = target:Expr "=" value:Expr ";"                    => Assign(target, value)
  Print  = "print" value:Expr ";"                            => Print(value)
  If     = "if" cond:Expr then:Block ("else" otherwise:(Block | Stmt.If))?
         => If(cond, then, otherwise)
  While  = "while" cond:Expr body:Block                      => While(cond, body)
  For    = "for" name:Name "in" source:Expr body:Block       => ForEach(name, source, body)
  Fn     = "fn" name:Name "(" params:Param,* ")" body:Block  => Function(name, params, body)
  Return = "return" value:Expr? ";"                          => Return(value)
  Unless = "unless" cond:Expr body:Block                     => `if ($cond) == false $body`
  Repeat = "repeat" count:Expr body:Block                    => `{
                                                                   let i = 0;
                                                                   while i < $count { $body i = i + 1; }
                                                                 }`
  Nested = body:Block
  Do     = value:Expr ";"
}

rule Block = "{" body:Stmt* "}"                              => Block(body)
rule Param = name:Name                                       => Param(name)

rule Expr {
  Int    = value:Integer                                     => IntLit(value)
  Text   = value:String                                      => TextLit(value)
  True   = "true"                                            => BoolLit(true)
  False  = "false"                                           => BoolLit(false)
  Var    = name:Name                                         => Var(name)
  List   = "[" items:Expr,* "]"                              => ListLit(items)
  Index  = object:Expr "[" index:Expr "]"                    => Index(object, index)
  Call   = callee:Expr "(" args:Expr,* ")"                   => Call(callee, args)
  Group  = "(" inner:Expr ")"                                => inner

  operators {
    left   "==", "!=", "<", "<=", ">", ">="
    left   "+", "-"
    left   "*", "/", "%"
    prefix "-"
  }
}

library {
  include std.runtime.collections
  fn length(xs: list<T>) -> Int   = Length(xs)
  fn append(xs: list<T>, x: T)    = Append(xs, x)
}

optimize lists {
  `reverse(reverse($xs))`  => `$xs`
  `length(reverse($xs))`   => `length($xs)`
}

test "arithmetic" {
  run `print 1 + 2 * 3;` prints "7"
}

test "functions" {
  run `
    fn fib(n) {
      if n < 2 { return n; }
      return fib(n - 1) + fib(n - 2);
    }
    print fib(30);
  ` prints "832040"
}

test "repeat keeps variables apart" {
  run `let i = 100; repeat 2 { print i; }` prints """
    100
    100
  """
}
```

## Things to try

- **No semicolons.** Add `layout { style: lines }` and write `end` instead of `";"`. See [layout](../reference/layout.md#lines-one-statement-per-line).
- **`and` and `or`.** Add `left "or"` and `left "and"` at the top of the operator table.
- **`count += 1`.** Add `AddTo = target:Expr "+=" value:Expr ";" => Update(target, Add, value)`.
- **Functions without names.** Add `Lambda = "|" params:Param,* "|" body:Expr => Lambda(params, body)`.
- **Your own words.** Change `"print"` to `"say"`. Nothing else needs to change.

**Next:** [A bigger language](bigger-language.md)
