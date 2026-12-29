# Syntax summary

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

All of Ling's syntax on one page.

## Names

| Written | Is |
|---|---|
| `Capital` | a rule, token, case, construct or Core node: a piece of the program being compiled |
| `small_letters` | a label, variable, helper function, setting or machine type |
| `Rule.Case` | one case of a rule |
| `Core.Name` | the original Core node, when you have replaced it |

## Reserved words

These cannot be used as labels or variables:

```text
and  as  at  attempt  break  continue  else  fail  false  fn  for  if  in  is
let  match  none  not  or  return  some  true  var  warn  when  while  without
```

All other words, such as `type`, `rule`, `test` and `optimize`, are special only at the start of a declaration.

## Comments

```ling
// to the end of the line
/* several lines */
/// documentation for the next declaration, used by `ling doc`
```

## Declarations

```ling
language Name { setting: value }
language Name extends "file.ling"

use "file.ling"
use "file.ling" as Prefix
use std.c.preprocessor
use language "file.ling" as Other
option name: type = default  "description"

token Name = pattern
token Name = pattern as conversion
token Name = scan function
skip pattern
skip nested "open" "close"
skip doc pattern
reserve "word", "word"
recover Rule at "text", "text"

rule Name = pattern
rule Name = pattern => meaning
rule Name { Case = pattern => meaning }
rule Name<X> = pattern
tight rule Name = pattern
extend rule Name { Case = pattern => meaning }
extend operators Name { after "+": left "text" => meaning }
replace Rule.Case = pattern => meaning
replace rule Name = pattern => meaning
replace token Name = pattern
remove Rule.Case

construct Name(part: Node) { scope { } type { } lower { } }
typeform Name(part: Type) { layout: type }

fn name(x: int) -> int = value
fn name(x: int) -> int { }
memo fn name(x: int) -> int { }
record Name { field: type }
enum Name { Variant, Other(field: type) }

optimize name { pattern => replacement when condition }
pass name(node: Kind) { }
check name(node: Kind) { }
analysis name(f: Function) { }

test "name" { }
test "name" for (a, b) in [ ] { }
test files "folder/*.ext"

explain "code" """text"""
preprocess name(tokens: list<Token>) -> list<Token> { }
```

**Settings blocks** contain `name: value` lines, one per line:
`layout` · `names` · `types` · `behavior` · `modules` · `library` · `macros` · `preprocessor` · `checks` · `messages` · `diagnostics` · `pipeline` · `target` · `format` · `editor`

A value can have settings of its own: `memory: gc { pause_target: "5ms" }`. Several values are separated by commas.

## Grammar patterns

| Write | Matches |
|---|---|
| `"text"` | this text |
| `Rule`, `Rule.Case`, `Token` | that rule, case or token |
| `label:pattern` | the pattern, and names it |
| `A B` · `A \| B` · `( )` | sequence · choice · group |
| `A?` · `A*` · `A+` | optional · any number · at least one |
| `A,*` · `A,+` | separated by commas |
| `list(A, sep, min:, trailing:)` | any separator |
| `&A` · `!A` | look ahead: is next · is not next |
| `A ~ B` | no space between |
| `soft "word"` | a word that is not reserved |
| `A without B` | `A`, but not in the form `B` |
| `… when condition` | only if the condition is true |
| `A else "message"` | `A`, with your own error message |
| `prefer` · `avoid` before a case | wins · loses when there are two readings |
| `end` · `newline` · `indented(A)` · `aligned(A)` | [layout](layout.md) |
| `balanced` | tokens with matching brackets |

Only in tokens: `"a".."z"`, `A except B`, `until "x"`, `same(label)`, `category("Lu")`, and [character classes](grammar.md#tokens).

## Operator tables

```ling
operators {
  right  "="
  left   "+", "-" => Sub
  none   "=="
  chain  "<", "<="
  prefix "-", Cast
  postfix "?"
  declared Operator by Decl.Fixity => (name, left, right) => meaning
}
```

Loosest first.

## Meanings and nodes

| Write | Is |
|---|---|
| `Node(a, b, option: c)` | a Core node or construct |
| `` `text` `` | a quote in your language |
| `` Rule`text` `` | a quote read with a certain rule |
| ` ``text`` ` | a quote that can contain backticks |
| `$x` · `${code}` | a part · a calculated part |
| `$xs...` · `$xs,...` | all of a list · with commas |
| `$$` | a dollar sign |
| `=> fail "…"` | this syntax is a mistake |

## Rewrite rules

| Write | Is |
|---|---|
| `a => b` | replace `a` with `b` |
| `a <=> b` | either way; with `strategy: search` |
| `cost a = n` | the cost of a form; with `strategy: search` |

## Helper code

```ling
let x = 1
var y = 2
y = y + 1
if a { } else if b { } else { }
match x { Pattern => value, Pattern if cond => value, _ => value }
for x in xs { }
while cond { }
x => x + 1
(a, b) => a + b
[f(x) for x in xs if cond]
map { "key": value }
"text with {value}"
x is Pattern
x ?? fallback
x?.part
attempt { }
fail "message" at node
```

## The grammar of grammars

Ling's own rules, written in Ling:

```ling
language Ling

rule File = header:Header? items:Item*

rule Item {
  Token  = "token" name:Upper "=" (pattern:Choice conversion:Conversion? | "scan" scanner:Lower)
  Single = tight_rule:"tight"? "rule" name:Upper params:Params? "=" shape:Shape
  Many   = "rule" name:Upper params:Params? title:String? "{" cases:Case* table:Operators? "}"
}
rule Case       = rank:("prefer" | "avoid")? name:Upper "=" shape:Shape
rule Shape      = pattern:Choice ("when" cond:Code)? ("=>" meaning:Code)?
rule Choice     = options:list(Sequence, "|", min: 1)
rule Sequence   = pieces:Piece+
rule Piece      = (label:Lower ":")? atom:Atom repeat:Repeat? ("else" message:String)?
rule Repeat {
  Optional = "?"
  Any      = "*"
  Some     = "+"
  AnyList  = "," "*"
  SomeList = "," "+"
}
rule Atom {
  Text    = soft:"soft"? text:String
  Ref     = name:Upper ("." case:Upper)? args:Args?
  Group   = "(" inner:Choice ")"
  Next    = "&" inner:Atom
  NotNext = "!" inner:Atom
  Without = inner:Atom "without" excluded:list(Excluded, ",", min: 1)
  Call    = name:Lower "(" args:list(Choice, ",") ")"
  Joined  = "~"
}
```

`Upper` and `Lower` are names that start with a capital or a small letter. `Header`, `Params`, `Args`, `Operators`, `Excluded`, `Conversion` and `Code` are left out for length.
