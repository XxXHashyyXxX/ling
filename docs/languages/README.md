# Language guides

> This guide shows how the language fits the design. It is ahead of the implementation; see [how far this version gets](../status.md#what-that-means-for-the-language-guides).

These guides show how existing languages map onto Ling. Each one covers the parts that are known to be hard, with the Ling code for them, and says plainly what is left over.

The guides show the instructive code, not complete definitions. Small rules and helper functions that are used but not shown, such as `path_type` in the Rust guide, are a few lines of ordinary code.

| Guide | Hard parts covered |
|---|---|
| [C](c.md) | preprocessor, declarators, typedef names, integer conversions, undefined behavior |
| [C++](cpp.md) | building on C, templates, overloading, classes, the most awkward ambiguities |
| [Rust](rust.md) | ownership, traits, macros, patterns |
| [Java](java.md) | classes, erased generics, overloading, checked exceptions |
| [JavaScript](javascript.md) | optional semicolons, regular expressions, prototypes, `this`, async |
| [TypeScript](typescript.md) | building on JavaScript, structural and calculated types |
| [Python](python.md) | indentation, dynamic scoping rules, special methods, generators |
| [Haskell](haskell.md) | layout, laziness, type classes, `do` |

## Which feature handles what

| | C | C++ | Rust | Java | JS | TS | Python | Haskell |
|---|---|---|---|---|---|---|---|---|
| [`layout`](../reference/layout.md) | free | free | free | free | semicolons | semicolons | indent | offside |
| [`types` mode](../reference/types.md#modes) | static | static | static | static | dynamic | gradual | dynamic | inferred |
| [generics](../reference/types.md#generics) | – | templates | specialize | erase | – | erase | – | dictionary |
| [subtyping](../reference/types.md#subtypes) | none | nominal | none | nominal | – | structural | – | none |
| [overloads](../reference/names.md#overloading) | forbid | by_type | forbid | by_type | forbid | forbid | forbid | forbid |
| [memory](../reference/behavior.md#memory) | manual | manual | owned | gc | gc | gc | counted or gc | gc |
| [errors](../reference/behavior.md#errors) | traps | exceptions | results | exceptions | exceptions | exceptions | exceptions | exceptions |
| [overflow](../reference/behavior.md#numbers) | undefined | undefined | trap | wrap | (floats) | (floats) | grow | wrap |
| [objects](../reference/behavior.md#objects) | fixed | fixed | fixed | fixed | prototypes | prototypes | open | fixed |
| [evaluation](../reference/behavior.md#evaluation) | strict | strict | strict | strict | strict | strict | strict | lazy |
| [macros](../reference/macros.md) | preprocessor | preprocessor, templates | pattern, function | – | – | – | – | – |

A new language can combine any of these: Python's look with Rust's ownership is a matter of settings and grammar.

## How much work is it?

These are **design targets** for one person who knows the language well. They have not been measured, because Ling does not exist yet.

| Language | A useful subset | Most everyday programs | Everything |
|---|---|---|---|
| Your own small language | under an hour | – | – |
| Your own larger language | days | 1–3 weeks | – |
| C | 2–3 days | 1–2 weeks | months |
| Java, Python, JavaScript (language only) | 3–5 days | 2–4 weeks | many months |
| TypeScript, on top of JavaScript | 1 week | 3–6 weeks | very long |
| Rust, Haskell | 1–2 weeks | 1–3 months | very long |
| C++ | 2–3 weeks | months | years |

The last column is so different because of three things that no compiler tool can remove:

1. **Standard libraries.** Java's class library and Python's modules are much larger than their compilers. You can often compile the existing library, once your compiler is complete enough.
2. **Accidental details.** Real programs depend on things such as the exact text of an error, or the order in which a dictionary is printed.
3. **Existing binaries.** Loading `.class` files, CPython extension modules or C++ libraries means matching another implementation byte by byte.

If your goal is to run existing software, use the existing compiler. These guides are useful for making a dialect, a subset for a special purpose, a checker, a translator, or a new language with a familiar look.

## Working on an existing language

1. Start with expressions, functions and `print`, and get one program running.
2. Use `ling test --compare "python3 {file}"` (or whichever reference compiler) from the first day.
3. Add syntax in the order in which your sample programs need it.
4. Turn on `ling test --fuzz` once the grammar is complete.
5. Run the language's official test suite last. It will find many small things.
