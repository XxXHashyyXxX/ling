# Ling documentation

> These pages describe the whole design. Not all of it is built: [what works today](status.md) says which parts are, and `ling` tells you when you use one that is not.

## Learn

| Page | For | Time |
|---|---|---|
| [Getting started](learn/getting-started.md) | everyone | 5 minutes |
| [How Ling works](learn/concepts.md) | everyone | 10 minutes |
| [Your first language](learn/first-language.md) | beginners | under an hour |
| [A bigger language](learn/bigger-language.md) | after the first tutorial | a weekend |
| [Cookbook](learn/cookbook.md) | "how do I add…?" | as needed |

## Reference

| Page | Covers |
|---|---|
| [Language files](reference/language-files.md) | the header, several files, building on another language, compiler options |
| [Grammar](reference/grammar.md) | rules, tokens, operators, ambiguity, syntax errors |
| [Layout](reference/layout.md) | line breaks, indentation, optional semicolons |
| [Meanings](reference/meanings.md) | `=>`, quotes, constructs |
| [Core](reference/core.md) | every built-in building block |
| [Names](reference/names.md) | scopes, overloading, members, visibility |
| [Types](reference/types.md) | type systems, generics, conversions, your own types |
| [Behavior](reference/behavior.md) | memory, errors, evaluation, numbers, threads, objects |
| [Optimizations](reference/optimizations.md) | rewrite rules, search, passes |
| [Checks](reference/checks.md) | your own checks and analyses |
| [Diagnostics](reference/diagnostics.md) | error messages, fixes, translations |
| [Helper code](reference/helpers.md) | the small language for calculations inside the compiler |
| [Macros](reference/macros.md) | preprocessors, macros, templates, compile-time code |
| [Modules and libraries](reference/modules.md) | imports, the standard library, calling C |
| [Testing](reference/testing.md) | tests, fuzzing, comparing with another compiler |
| [Tools](reference/tools.md) | commands, editors, formatter, debugger |
| [Backend](reference/backend.md) | LLVM, targets, assembly |
| [Syntax summary](reference/syntax.md) | everything on one page |

## Language guides

[Overview and comparison](languages/README.md) · [C](languages/c.md) · [C++](languages/cpp.md) · [Rust](languages/rust.md) · [Java](languages/java.md) · [JavaScript](languages/javascript.md) · [TypeScript](languages/typescript.md) · [Python](languages/python.md) · [Haskell](languages/haskell.md)

## Design

[What works today](status.md): what is built and what is not.

[Design notes](design.md): why Ling is the way it is, how the code is organized, and what is undecided.

## Find it by question

| Question | Answer |
|---|---|
| Why does my program parse wrongly? | [`ling show tree`](reference/tools.md#ling-show), [ambiguity](reference/grammar.md#ambiguity) |
| How do I set operator precedence? | [operators](reference/grammar.md#operators) |
| How do I get rid of semicolons? | [`style: lines`](reference/layout.md#lines-one-statement-per-line) |
| Which building block do I need? | [Core](reference/core.md) |
| How do I add syntax that is just shorthand? | [quotes](reference/meanings.md#3-write-it-in-your-own-language) |
| How do I make a feature that does not exist elsewhere? | [constructs](reference/meanings.md#writing-your-own-construct) |
| How do I choose between garbage collection and ownership? | [memory](reference/behavior.md#memory) |
| How do I make types optional? | [modes](reference/types.md#modes) |
| How do I give programs a standard library? | [the `library` block](reference/modules.md#the-library-block) |
| Why was my optimization not applied? | [`ling trace`](reference/optimizations.md#seeing-the-effect) |
| How do I improve an error message? | [diagnostics](reference/diagnostics.md) |
