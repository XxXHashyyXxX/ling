# Modules and libraries reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

This page covers how *programs* written in your language are split into files, and how you provide them with a standard library. To split a *Ling* definition into files, see [language files](language-files.md).

## Imports

```ling
modules {
  style: files
}

rule Item {
  Import   = "import" path:String ("as" alias:Name)? ";"                     => Import(path, alias: alias)
  FromPath = "import" "{" names:ImportItem,+ "}" "from" path:String ";"      => Import(path, names: names)
  Export   = "export" item:Item                                              => Export(item)
}
rule ImportItem = name:Name ("as" alias:Name)?                               => ImportName(name, alias: alias)
```

```js
import "shapes" as shapes;
import { area, perimeter as edge } from "geometry";
```

That is enough for programs with several files. Files are found, compiled once, in parallel, and compiled again only if something they depend on has changed.

| Setting | Values (default first) | Meaning |
|---|---|---|
| `style` | `files`, `folders`, `packages`, `headers`, `none` | what one module is |
| `path_separator` | `"/"` | what separates the parts of a path in an import; `"."` for Java and Python |
| `search` | `"."`, … | folders to look in |
| `extensions` | the language's own | file endings to try |
| `index` | none | the file that stands for a folder: `"__init__.py"`, `"mod.rs"`, `"index.js"` |
| `cycles` | `allow`, `forbid` | whether modules may import each other in a circle |
| `exports` | `marked`, `all` | whether only `Export`ed names are visible |
| `run_once` | `true` | whether top-level code runs at the first import |
| `find` | none | a helper function that finds the file |

**Java**

```ling
modules {
  style: packages
  path_separator: "."
  search: "src", "lib"
}
```

**Python**

```ling
modules {
  style: folders
  path_separator: "."
  index: "__init__.py"
  exports: all
}
```

**Your own search rule.** `file_exists` can be used here, and only here:

```ling
modules {
  style: files
  find: find_module
}

// Relative paths first, then every `node_modules` folder on the way up
fn find_module(path: text, from: text) -> text? {
  if path.starts_with(".") { return first_existing(["{from}/{path}.js", "{from}/{path}/index.js"]) }
  for folder in parents(from) {
    let base = "{folder}/node_modules/{path}"
    if first_existing(["{base}.js", "{base}/index.js"]) is some(f) { return some(f) }
  }
  return none
}

fn first_existing(paths: list<text>) -> text? = paths.find(p => file_exists(p))
```

## The `library` block

Everything a program can use without declaring it:

```ling
library {
  // Written in your own language
  prelude "lib/prelude.tiny"

  // Functions from C libraries
  extern fn sqrt(x: Float) -> Float
  extern fn getenv(name: cstring) -> cstring?
  extern fn compress(to: ptr<u8>, to_size: ptr<c_size>, from: ptr<u8>, size: c_size) -> c_int from "z"

  // Core nodes as functions
  fn length(xs: list<T>) -> Int = Length(xs)
  fn assert(ok: Bool, message: Text) = Assert(ok, message)

  // Ready-made pieces that come with Ling
  include std.runtime.text              // upper, lower, split, …
  include std.runtime.collections
  include std.runtime.files
}
```

| Line | Provides |
|---|---|
| `prelude "file"` | a file in your language, imported into every program |
| `module "name" = "file"` | a file that programs have to import |
| `extern fn … from "lib"` | a C function; without `from`, it comes from the C library |
| `extern fn … = "symbol"` | a C function that has a different name in the library |
| `fn … = Node` | a function that is replaced by a Core node |
| `include std.runtime.…` | part of [Ling's runtime library](#lings-runtime-library) |

**Write as much of your library as you can in your own language.** You will find missing features and bad error messages quickly, and the optimizer can see through it.

A `prelude.tiny`:

```rust
fn map(xs, f) {
  let out = [];
  for x in xs { append(out, f(x)); }
  return out;
}

fn sum(xs) {
  let total = 0;
  for x in xs { total = total + x; }
  return total;
}
```

Functions with [rewrite rules](optimizations.md#rewrite-rules) should be marked, so they are still there when the rules run: `keep_calls: map, filter, reverse`.

## Calling C

`Extern` lets programs declare C functions themselves:

```ling
rule Item {
  Extern = "extern" "fn" name:Name "(" params:Param,* rest:("," "...")? ")" "->" result:Type
           ("from" library:String)? ";"
         => Extern(name, params, result: result, library: library, variadic: rest is some(_))
}
```

```rust
extern fn puts(s: CString) -> CInt;
extern fn SDL_Init(flags: U32) -> CInt from "SDL2";
```

Values are converted where it is safe: text to `cstring`, functions to function pointers, structs by the C layout rules if they are marked `layout: c`.

To use a C header without writing declarations:

```ling
use std.c.headers

rule Item {
  UseC = "use" "c" path:String ";"      => ImportHeader(path)
}
```

`ImportHeader` reads functions, structs, enums and simple constants. Macros that contain code are skipped, with a note.

## Being called from C

```ling
rule Item {
  Public = "public" "c" "fn" name:Name "(" params:Param,* ")" "->" result:Type body:Block
         => Function(name, params, body, result: result, linkage: c)
}
```

`tiny build math.tiny --library` writes `libmath.a`, `libmath.so` (or `.dylib`, `.dll`) and a header `math.h`.

## Compiling files separately

Each file produces an object file and an *interface* with the types and signatures of what it exports. Changing the body of a function only recompiles that file. Changing its signature recompiles the files that use it.

Generic functions, macros and small inline functions are stored in the interface, so they can be used from other files. `--whole-program` compiles everything as one unit.

For languages with headers, such as C, use `style: headers`. Every source file is then compiled alone, `#include` is handled by the [preprocessor](macros.md#preprocessors), and the linker connects the results.

## Ling's runtime library

| Module | Contains |
|---|---|
| `std.runtime.text` | text functions, Unicode, formatting |
| `std.runtime.collections` | lists, maps, sets, sorting |
| `std.runtime.math` | mathematical functions, random numbers |
| `std.runtime.files` | files, folders, standard input and output |
| `std.runtime.time` | clock, dates, sleeping |
| `std.runtime.net` | TCP, UDP |
| `std.runtime.tasks` | thread pool, event loop, channels |
| `std.runtime.regex` | regular expressions |
| `std.runtime.bignum` | `bigint` and `decimal` |
| `std.runtime.reflect` | types and fields at run time |

Only the parts a program uses are linked into it. The runtime does not include Ling's compiler unless [`eval`](behavior.md#running-code-from-text) is on.

**Next:** [Language files](language-files.md)
