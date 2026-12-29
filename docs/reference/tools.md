# Tools reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

There are two commands to know: `ling`, which works on your language definition, and the compiler you build with it, which in these examples is called `tiny`.

## The `ling` command

| Command | Does |
|---|---|
| `ling new NAME` | creates a folder with a small working language |
| `ling check` | looks for mistakes in the definition; *(planned)* `--deep` searches harder for ambiguity, `--stats` reports on the parser |
| `ling run FILE` | compiles a program in your language and runs it |
| `ling repl` | lets you type programs line by line |
| `ling test` | runs the [tests](testing.md) |
| `ling build` | builds a stand-alone compiler for your language |
| `ling show STAGE FILE` | shows what a program looks like at some stage |
| `ling trace FILE` | shows which optimizations were applied |
| `ling explain CODE` | prints an `explain` text of the language; without a code, lists them |
| `ling fmt` | *(planned)* formats your `.ling` files |
| `ling editor` | *(planned)* creates an editor extension for your language |
| `ling doc` | *(planned)* creates a reference manual from your grammar and comments |

`ling` uses the `.ling` file with a `language` header in the current folder. Use `--language path/to/file.ling` for another.

### `ling new`

```console
$ ling new tiny
Created tiny/
  tiny.ling            the language
  examples/hello.tiny  a program
$ ling new snake --from indent
```

Starting points for `--from`: `tiny` (default), `calculator`, `typed`, `indent`, `dynamic`.

### `ling show`

The best way to find out why something does not work is to look at each stage:

| Stage | Shows |
|---|---|
| `tokens` | the words the program was split into |
| `tree` | the syntax tree, with rule and case names |
| `names` | which declaration each name refers to |
| `types` | the type of every expression |
| `core` | the meaning, after your optimizations; `--before` for before them |
| `llvm` | LLVM IR |
| `asm` | machine code |

```console
$ echo 'print 1 + 2 * 3;' > sum.tiny
$ ling show tree sum.tiny
Program
└─ Stmt.Print
   └─ value: Expr +
      ├─ left:  Expr.Int 1
      └─ right: Expr *
         ├─ left:  Expr.Int 2
         └─ right: Expr.Int 3

$ ling show core sum.tiny
Print(Add(IntLit(1), Mul(IntLit(2), IntLit(3))))
```

*(Planned:)* `ling show tree --live` opens a view that changes while you type.

## The compiler you build

```console
$ ling build
Built ./tiny (tiny 0.3.0)
$ ./tiny run hello.tiny
Hello!
```

`tiny` is one file. People who use your language do not need Ling. To make programs, they need a linker, which comes with any C compiler.

| Command | Does |
|---|---|
| `tiny run FILE` | compiles in memory and runs |
| `tiny build FILE -o OUT` | makes an executable |
| `tiny check FILE` | reports mistakes only |
| `tiny fmt FILE` | *(planned)* formats |
| `tiny repl` | interactive use |
| `tiny lsp` | *(planned)* runs the language server for editors |
| `tiny explain CODE` | explains an error |

Options that every compiler has:

| Option | Meaning |
|---|---|
| `-O0` … `-O3`, `-Os` | how much to optimize; the default is `-O2` |
| `--debug` | *(planned)* adds information for debuggers |
| `--target TRIPLE` | builds for another system; so far only together with `--object` or `--emit` |
| `--object` | makes an object file; *(planned)* `--library` |
| `--emit llvm`, `--emit asm` | writes the intermediate stage |
| `--whole-program` | *(planned)* optimizes all files together |
| `--sanitize` | *(planned)* adds checks for memory errors and data races |
| `--messages json`, `--messages short` | other message formats |
| `--allow CODE`, `--deny CODE` | turns a warning off, or into an error |
| `--fix` | *(planned)* applies suggested fixes |

Add your own with [`option`](language-files.md#compiler-options).

## Editor support

*This part is planned; it does not work yet.*

`ling editor vscode` creates an extension that uses `tiny lsp`. `ling editor` also knows `neovim`, `helix`, `zed`, `emacs` and `sublime`. These work without any setup:

- syntax colors
- errors while typing, with fixes
- hover for types and documentation comments
- go to definition, find uses, rename
- completion of names, members and keywords
- outline, folding and formatting

Improve the result where Ling cannot guess:

```ling
editor {
  color Expr.Var: when name.declaration is Function => function
  color Attribute: decorator
  complete Stmt.For: "for ${1:item} in ${2:items} {\n  $0\n}"
  outline Item.Test: (t) => "test {t.name}"
  hint Let: (l) => ": {type_of(l.value)}" when l.type == none
}
```

`ling editor --grammar textmate` and `--grammar tree-sitter` write only a syntax definition, for websites and tools.

## Formatter

*This part is planned; it does not work yet.*

`tiny fmt` puts programs in a standard form. It keeps comments, and never changes what a program means. The defaults are based on your grammar: a rule with `{`, a list and `}` puts each item on its own line, commas are followed by a space, operators have spaces around them.

```ling
format {
  width: 100
  indent: 2
  blank_lines Item: 1                  // between items
  break Expr.Call.args: all_or_none    // one per line if they do not fit
  space Expr.Range: none               // 1..5, not 1 .. 5
  align Match.arms: "=>"
  brace_style: same_line
  trailing_comma: when_broken
}
```

## Debugging programs

*This part is planned; it does not work yet.*

With `--debug`, programs work in `lldb` and `gdb`. You can stop at lines of your language, step, and look at variables by their own names and types. Code made by a quote or construct is shown as the syntax it came from.

```ling
target {
  debug_show List: (xs) => "[{xs.items.join(", ")}]"
}
```

## Interactive use

`tiny repl` and `ling repl` keep what you have typed and show what each new line prints. A line with an open bracket waits for the rest.

| Command | Does |
|---|---|
| `:tree CODE` | shows how the code is read |
| `:core CODE` | shows what it means |
| `:load FILE` | adds a file |
| `:clear` | forgets everything |
| `:quit` | leaves |

Behind the scenes, everything you typed is compiled and run again for each line, and only the new output is shown. That is fast enough for small experiments, but a line that takes long, or that changes a file, does so every time.

**Next:** [Backend](backend.md)
