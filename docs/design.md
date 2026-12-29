# Design notes

Why Ling is designed this way, what it costs, what is still undecided, and in which order it could be built.

## Goals

1. A beginner makes a small working language in under an hour.
2. An experienced person makes a complex language in days to weeks.
3. The design does not exclude any major language: C, C++, Rust, Java, JavaScript, TypeScript, Python and Haskell must all be expressible.
4. Whoever writes the definition only writes what is particular to their language.

Goals 1 and 3 pull in opposite directions. The answer is levels: every feature has a one-word form for the usual case, and a way to take over completely. Beginners never need to see the second one.

**Not goals:** making existing compilers obsolete, being compatible with any language's binary files, and being a general-purpose programming language.

## Main decisions

### Meaning comes from a library of building blocks

*Alternative: derive meaning from the grammar alone.* That cannot work: `a ? b : c` does not say that it is a condition.

*Alternative: let users write type rules and code generation, as in most compiler frameworks.* That is general but slow to learn, and everybody writes `while` again.

Ling has a large set of typed building blocks (Core), and the user names the one that is meant. The cost is that Core has to be large and well designed. It is the heart of the project. The rule for adding a node: at least two of the eight reference languages need it, or it cannot be expressed as a construct without losing speed or good messages.

### Settings change what Core nodes do

`Add` can trap, wrap or grow; `Function` can be specialized or erased. The alternative, separate nodes such as `AddWrapping`, would make every grammar depend on these decisions. The cost is that the combinations have to be tested. Some make no sense (`memory: owned` with `mode: dynamic`), and `ling check` has to reject them with a reason.

### The parser accepts every context-free grammar

*Alternative: PEG.* It is simple and never ambiguous, but it hides mistakes: the first alternative wins without a word, and left recursion needs special treatment.
*Alternative: LALR.* It is fast, but "shift/reduce conflict" is not a message for beginners, and C++ does not fit.

Ling uses a generalized parser and reports ambiguity with an example. The cost is speed in the worst case, which is why deterministic parts should be compiled to a direct parser. Ambiguity cannot be decided in general, so there has to be a fallback at run time. It is defined, and it prints a warning.

### The lexer follows the parser

Only tokens that are possible at the current position are tried. This removes lexer modes, the `>>` problem and the regular expression problem. The cost: a lexer that depends on parser state is harder to make fast and to use alone, for example for syntax coloring.

### Quotes in the language being defined

Shorthand syntax, optimizations and tests all use the user's own syntax. A beginner can write an optimization on the first day. The quotes are parsed while the definition is checked, which means that the parser has to be available before the rest of the definition is processed.

### Capitals for pieces of the program

`If(…)` builds code, `if` decides in the compiler. Confusing these two levels is the usual difficulty with languages that generate code. A visible difference costs nothing.

### Helper code has no side effects

No files, no global variables, trees that cannot change. This makes results reusable, which incremental compilation and editor support depend on. It also rules out some classic compiler techniques that update tables in place.

### Tools are not optional extras

Formatter, language server and debugger information come from the same definition. A new language without them is hard to use, and adding them later is more work than the compiler.

## Fit with the current crate

The dependencies in `Cargo.toml` match the design:

| Crate | Role |
|---|---|
| `inkwell` with `llvm23-1` | LLVM IR, optimization, object files, and the in-memory engine for `run` |
| `ariadne` | diagnostics; the examples in these pages follow its style |
| `clap` | the `ling` command and the compilers it builds |
| `unicode-normalization` | comparing names in NFC |

Added for the implementation: `unicode-ident`, which knows which characters can be part of a name, and `cc`, which compiles the runtime library when Ling is built. An editor server will need a crate for the language server protocol, and probably one for incremental computation.

A compiler that `ling build` makes is the Ling program itself with the files of the definition attached. That avoids generating and compiling Rust code, and works on machines without Rust. Generated parsers could follow as an optimization.

## Open questions

These need a decision before or during the implementation.

1. **Dynamic languages.** Compiling again for observed types, and going back when they change, is a project of its own. LLVM is also slow to start. A simple version (inline caches, one compiled form) should come first, and the design allows for that.
2. **Garbage collection with LLVM.** Precise stack maps work, but need care with optimization. A conservative stack scan is the realistic start; it excludes moving objects.
3. **Checking rewrite rules.** Random tests are planned. An SMT solver could prove rules about whole numbers, at the price of a large dependency.
4. **`names_type` while parsing.** Following several readings at once, when they declare different names, needs one scope for each reading. The C++ guide depends on it.
5. **Order-independent typing.** Waiting rules are pleasant to write but can hide endless waiting. It has to be shown that messages stay understandable.
6. **How much of the trait solver should be configurable?** Rust, Haskell and Go differ in more ways than the present settings express.
7. **Two ways to name parts.** `Let(name, value)` and `Let(name: n, value: v)` are both allowed. Should grammars use only one?
8. **Versions.** How can Core grow without breaking existing definitions? One idea is `language Tiny { ling: "1" }`.

## Risks

| Risk | What reduces it |
|---|---|
| Core becomes too large to be learned | tutorials use ten nodes; the reference is grouped; `ling check` suggests nodes |
| Settings interact in surprising ways | reject combinations nobody has tested, instead of guessing |
| Messages mention internals | every message is tested with programs, not only with definitions |
| "Any language" is misunderstood as "every detail" | *What is left* in every guide |
| The documentation promises too much | this page, and the status note at the top of the README |

## How the code is organized

```text
src/
  main.rs             the start
  cli/                the commands: run, build, new, trace, …
    lint.rs             ling check
    show.rs             ling show
    testing.rs          ling test
  driver.rs           connects all the steps below
  definition/         reads .ling files: their contents (ast), the reader, the settings (conf)
  syntax/             the grammar of a language, and the parser that follows it; layouts; syntax errors
  meaning/            from syntax to Core nodes: helper code, quotes, constructs (interp), the table of Core nodes (core)
  typing/             names and types: declarations (decl), expressions (infer), questions about types (check)
  optimize/           rules, passes and checks (opt), analyses (flow)
  codegen/            LLVM IR (ir); running in memory, object files and linking (backend)
  diag.rs             messages and source positions
library/std/        the library for languages, written in Ling
runtime/            the C code that is linked into every program: garbage collector, texts, lists, maps, dynamic values
examples/           ten small languages, each with programs and tests
tests/
  languages.rs        runs everything below, and the examples
  languages/          test languages, grouped by what they test
```

Two decisions made along the way: LLVM IR is written as text and then read by LLVM, which keeps the generator easy to follow and lets `ling show llvm` show exactly what was produced. When a language has rewrite rules, a program is checked twice: first as it was written, for the messages, and again after the rules, for the machine code.

## The order of work

Milestones 1 to 5 and 7 are done, 6 without formatter and language server, and the pointers of 8. [What works today](status.md) has the details.

Each milestone is useful alone. The page in brackets is its specification.

| | Milestone | Works afterwards |
|---|---|---|
| 1 | Read `.ling` files; rules, tokens, operators; `ling show tree` ([grammar](reference/grammar.md)) | trying out grammars |
| 2 | About 25 Core nodes, inferred basic types, LLVM, `ling run` ([core](reference/core.md)) | the [first tutorial](learn/first-language.md), up to step 5 |
| 3 | Text, lists, a simple garbage collector, quotes, tests | the whole first tutorial |
| 4 | Constructs, helper code, rewrite rules, checks | languages with features of their own |
| 5 | Static types, structs, enums, matching, generics, modules | the [second tutorial](learn/bigger-language.md) |
| 6 | `ling build`, formatter, language server | giving a language to others |
| 7 | Layouts, classes, exceptions, dynamic mode | subsets of Python, JavaScript, Java |
| 8 | Preprocessor, C layout, manual memory | C |
| 9 | Async, ownership, templates, laziness, type calculation | subsets of the remaining languages |

After milestone 3, each step in the tutorials can be an automatic test: every ` ```ling ` example with a stated output is a test case that already exists.
