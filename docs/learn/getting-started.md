# Getting started

## Install

You need Rust and LLVM 23.

```console
$ git clone <this repository>
$ cd ling
$ cargo install --path .
$ ling --version
```

| System | Getting LLVM 23 |
|---|---|
| Debian, Ubuntu | packages from <https://apt.llvm.org> |
| macOS | `brew install llvm` |
| Windows, others | a build from the LLVM releases page |

If the build cannot find LLVM, set `LLVM_SYS_231_PREFIX` to the folder that LLVM is in. The build also needs a C compiler, for the small runtime library that programs are linked with. So far this has been tried on Linux only.

People who only *use* a language made with Ling need neither Rust nor LLVM. They get a single program. To make executables with it they need a linker, which comes with any C compiler; to `run` programs they do not.

## Make a language in five minutes

```console
$ ling new hello
$ cd hello
```

Replace the contents of `hello.ling` with:

```ling
language Hello

rule Program = Greeting*

rule Greeting = "greet" who:String      => Print(Interpolate([TextLit("Hello, "), who, TextLit("!")]))
```

This contains a common first mistake. Run `ling check` to see it:

```text
Error: `Interpolate` needs nodes, but `who` is plain text
   ╭─[hello.ling:5:83]
 5 │ rule Greeting = "greet" who:String      => Print(Interpolate([TextLit("Hello, "), who, TextLit("!")]))
   │                                                                                   ─┬─
   │                                                                                    ╰── a token's value is text
───╯
  help: make a text literal from it: TextLit(who)
```

Follow the advice:

```ling
rule Greeting = "greet" who:String      => Print(Interpolate([TextLit("Hello, "), TextLit(who), TextLit("!")]))
```

Write a program in your new language, `world.hello`:

```text
greet "world"
greet "Ada"        // comments already work
```

```console
$ ling run world.hello
Hello, world!
Hello, Ada!
```

Now build a compiler that you can give to somebody else:

```console
$ ling build
Built ./hello (hello 0.1.0)
$ ./hello build world.hello -o world
$ ./world
Hello, world!
Hello, Ada!
```

`world` is a native program. It needs neither Ling nor your compiler.

## How you will work

Keep three things open: your `.ling` file, a small program in your language, and a terminal.

1. Add a case to the grammar.
2. Use it in your program.
3. Run `ling run`.
4. If the result surprises you, look at `ling show tree` (was it read correctly?) and then `ling show core` (does it mean the right thing?).
5. Add a [test](../reference/testing.md), so it keeps working.

## Where to go next

- **New to making languages?** Take the [one-hour tutorial](first-language.md).
- **You have made one before?** Read [how Ling works](concepts.md), then the [second tutorial](bigger-language.md).
- **You want to do one particular thing?** Look in the [cookbook](cookbook.md).
- **You want to implement an existing language?** See the [language guides](../languages/README.md).
