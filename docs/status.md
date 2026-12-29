# What works today

Ling was designed before it was built, and the design is larger than the first version. This page says which is which. Everything under *works* has a test in `examples/` or `tests/`.

**You do not have to remember this list.** If a definition uses something that is not there yet, `ling` says so and points to the place. Nothing is ignored without a message.

## Works

| Area | |
|---|---|
| [Grammar](reference/grammar.md) | all patterns, rules with parameters, operator tables, tokens, tight rules, soft keywords, conditions, `prefer`, ambiguity warnings, several syntax errors per file |
| [Layout](reference/layout.md) | `free`, `lines`, `semicolons`, `indent`, `offside` |
| [Meanings](reference/meanings.md) | Core nodes, quotes, helper functions, constructs with `scope`, `type` and `lower` |
| [Types](reference/types.md) | `inferred`, `static`, `gradual` and `dynamic` mode; generic functions and types, compiled once for each type; structs, enums, classes with one parent, interfaces; implicit and explicit conversions; operators as methods |
| [Names](reference/names.md) | scopes, shadowing, hygiene, overloading by number of arguments, unused names |
| [Behavior](reference/behavior.md) | garbage collection, exceptions, results and traps, overflow (`trap`, `wrap`, `saturate`, `undefined`), four kinds of truthiness, guaranteed tail calls |
| Low level | pointers, integers of 8 to 64 bits, arrays with a fixed size as variables, C functions, including ones like `printf` |
| [Optimizations](reference/optimizations.md) | rewrite rules on quotes and on Core nodes, conditions, passes, stages |
| [Checks](reference/checks.md) | checks, forward and backward analyses |
| [Modules](reference/modules.md) | imports, a prelude, library modules, `std.runtime.collections`, `std.runtime.text`, `std.runtime.math` |
| [Language files](reference/language-files.md) | several files, `extends`, `extend`, `replace`, `remove`, compiler options |
| [Tests](reference/testing.md) | everything in the table of tests except `format`; test files with `--update` |
| [Tools](reference/tools.md) | `new`, `check`, `run`, `repl`, `test`, `build`, `show`, `trace`, `explain`; stand-alone compilers with `run`, `build`, `check`, `repl` and `explain`; object files, LLVM IR and assembly |

## Not yet

| Area | |
|---|---|
| Tools | formatter (`fmt`), editor support and language server (`editor`, `lsp`), `doc`, debugger information, `--fix`, `--sanitize`, `--library`, linking for another system |
| Testing | `--rules`, `--fuzz`, `--coverage`, `--compare`, tests of the formatter |
| Memory | `counted`, `owned` (moves and borrows), `manual`, `arena` |
| Running | `lazy` evaluation, threads, async, generators, channels |
| Numbers | whole numbers without a limit (`overflow: grow`) |
| Types | `templates`, `erase` and `dictionary` generics, several parent classes, union types, sets, overloading by type, `typeform`, objects with prototypes |
| Declarations | static fields, properties, destructors, parameters that take all remaining arguments, unions, `goto`, arrays with a fixed size as fields |
| Checking | visibility: `private` can be written, but nothing enforces it |
| Languages with macros | `macros`, `preprocess`, a language inside a language (`use language … as`) |
| Optimizations | `strategy: search`, `pipeline`, analyses across functions |
| Messages | the `messages` block, translations |
| Library | everything in `std` that is not named above |

Two things that differ from what you may expect:

- **Exceptions and traps are separate.** `catch` handles what a program throws. An index outside a list, a division by zero or a missing key stops the program, also in a dynamic language.
- **The garbage collector does not look into memory from C's `malloc`.** Do not keep the only reference to a list or a text there.

## What that means for the language guides

The [guides](languages/README.md) describe how eight large languages fit the design. None of them can be built completely with this version. This is how far the pieces reach:

| Language | Possible now | Missing most |
|---|---|---|
| C | functions, structs, pointers, arrays, calling C libraries; see `tests/languages/c/cee.ling` | preprocessor, unions, `goto`, arrays in structs, manual memory |
| C++ | classes with one parent | templates, overloading by type, destructors |
| Rust | structs, enums, matching, `?`, traits | ownership, macros |
| Java | classes, interfaces, exceptions | static fields, erased generics, the library |
| JavaScript, TypeScript | the syntax, closures, objects as maps, exceptions | prototypes, async, calculated types |
| Python | the syntax, dynamic values, exceptions | unlimited numbers, generators, special methods |
| Haskell | the layout, functions, matching | laziness, type classes with dictionaries |

A language **of your own**, of the size of the ones in the two tutorials, can be made completely.

## Tested on

Linux on x86-64 with LLVM 23.1. The code has parts for macOS and Windows, but nobody has tried them yet.
