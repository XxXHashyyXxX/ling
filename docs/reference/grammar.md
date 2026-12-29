# Grammar reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

The grammar describes what programs in your language look like. From it, Ling makes the lexer, the parser, the syntax tree, error recovery, syntax highlighting and a formatter.

**Contents:** [Rules](#rules) · [Pattern pieces](#pattern-pieces) · [Labels](#labels-name-the-parts) · [Tokens](#tokens) · [Whitespace and comments](#whitespace-and-comments) · [Keywords](#keywords) · [Operators](#operators) · [Tight rules](#tight-rules) · [Rules with parameters](#rules-with-parameters) · [Conditions](#conditions-with-when) · [Restrictions](#restrictions-with-without) · [Ambiguity](#ambiguity) · [Error messages](#better-syntax-errors) · [Recovery](#error-recovery) · [What the parser can handle](#what-the-parser-can-handle)

## Rules

There are two forms. A rule with one shape uses `=`:

```ling
rule Block = "{" body:Stmt* "}"   => Block(body)
```

A rule with several shapes uses braces. Each shape is a *case* with a name:

```ling
rule Stmt {
  Print = "print" value:Expr ";"               => Print(value)
  While = "while" cond:Expr body:Block         => While(cond, body)
}
```

The full name of a case is `Stmt.Print`. Names of rules, cases and tokens start with a capital letter.

- **The first rule in the file is the start rule.** It has to match the whole program.
- The order of rules, and of cases within a rule, does not matter for matching.
- Rules can refer to themselves and to each other, including on the left: `Call = callee:Expr "(" … ")"` inside `rule Expr` is fine.
- The part after `=>` is the [meaning](meanings.md). It can be left out when a case has just one part; the case then means the same as that part.
- A rule continues on the next line if that line is indented further than the rule or starts with `=>` or `|`.

A single case can be used as a pattern. This lets `else if` work without allowing just any statement after `else`:

```ling
rule Stmt {
  If = "if" cond:Expr then:Block ("else" otherwise:(Block | Stmt.If))?
     => If(cond, then, otherwise)
}
```

## Pattern pieces

| Write | Matches |
|---|---|
| `"while"` | exactly this text |
| `Expr` | whatever the rule or token `Expr` matches |
| `A B` | `A`, then `B` |
| `A \| B` | either one |
| `( … )` | grouping |
| `A?` | `A` or nothing |
| `A*` | any number of `A`, including none |
| `A+` | one or more `A` |
| `A,*` | any number of `A`, separated by commas |
| `A,+` | one or more `A`, separated by commas |
| `list(A, sep, min: n, trailing: t)` | a list with any separator |
| `&A` | checks that `A` comes next, without using it up |
| `!A` | checks that `A` does not come next |
| `A ~ B` | `A` then `B` with no space or comment between |
| `newline` | a line break ([line-based layouts](layout.md) only) |
| `end` | the end of a statement ([layouts](layout.md) only) |
| `indented(A)` | an indented block of `A` ([layouts](layout.md) only) |
| `aligned(A)` | lines of `A` starting in the same column ([layouts](layout.md) only) |
| `balanced` | any tokens, as long as brackets match ([macros](macros.md) use this) |

`list` handles the variations between languages. `trailing` is `forbid` (default), `allow` or `require`:

```ling
rule Expr {
  Array  = "[" items:list(Expr, ",", trailing: allow) "]"             => ListLit(items)
  Matrix = "[" rows:list(Row, ";", min: 1) "]"                        => ListLit(rows)
  Tuple  = "(" first:Expr "," rest:list(Expr, ",", trailing: allow) ")"
         => TupleLit([first] + rest)
}
rule Row = cells:Expr+                                                => ListLit(cells)
```

## Labels name the parts

`cond:Expr` matches an `Expr` and calls it `cond`. The label can then be used in the meaning, in quotes, and in helper code as `node.cond`.

What a label holds depends on the pattern after it:

| Pattern | The label holds |
|---|---|
| `x:Expr` | one node |
| `x:Expr?` or `(… x:Expr …)?` | a node, or `none` |
| `x:Expr*`, `x:Expr,+`, `x:list(…)` | a list of nodes |
| `(… x:Expr …)*` | a list of nodes |
| `x:Name` (a token) | the token's value |
| `x:"mut"?` | `true` if it was there, otherwise `false` |
| `x:("+" \| "-")` | the text that matched |

A part without a label is available under its rule's name in small letters, provided it is the only one: `Expr ";"` can be used as `expr`. Labels are clearer, so this documentation always uses them.

A label can be used in several alternatives:

```ling
Import = "import" (name:Name | "{" name:Name "}") "from" path:String ";"
```

A label can be any word except the [reserved words](syntax.md#reserved-words). `type` is allowed; `else` is not, which is why the examples say `otherwise`.

## Tokens

Tokens are the words of your language. These exist without declaring them:

| Token | Matches | Value |
|---|---|---|
| `Integer` | `42`, `1_000`, `0xFF`, `0b1010`, `0o17` | a whole number of any size |
| `Decimal` | `3.14`, `1e9`, `2.5e-3` | a number |
| `String` | `"hello\n"` | the text, with escapes decoded |
| `Char` | `'a'`, `'\n'` | a character |
| `Name` | `total`, `_x1`, `größe` | the name |

`Name` accepts letters from every script, following the Unicode identifier rules, and treats two spellings of the same visible name as equal (NFC normalisation).

Declare a token to replace a default or add a new one:

```ling
token Integer = digit+                              as int
token Hex     = "0x" digits:hex_digit+              as int(digits, base: 16)
token Name    = letter (letter | digit | "_")*
token String  = "'" body:(any except "'")* "'"      as text(body)
token Color   = "#" digits:(hex_digit hex_digit hex_digit)    as text(digits)
```

`as` says how the matched text becomes a value:

| Write | Value |
|---|---|
| nothing | the matched text |
| `as int`, `as int(part, base: n)` | a whole number; `_` is ignored |
| `as float`, `as float(part)` | a number |
| `as text(part)` | text, unchanged |
| `as text(part, escapes: c)` | text with escapes decoded: `c`, `json`, `rust`, `python`, `java` or `javascript` |
| `as char(part, escapes: c)` | one character |
| `as regex(part, flags)` | a regular expression, checked while compiling |
| `as my_function` | the result of a [helper function](helpers.md) that takes the matched text |

Pieces that can be used inside a token:

| Piece | Matches |
|---|---|
| `digit`, `hex_digit`, `octal_digit`, `binary_digit` | one digit |
| `letter`, `upper`, `lower` | one letter from any script |
| `ident_start`, `ident_continue` | characters the Unicode standard allows in names |
| `space`, `newline`, `any` | a blank, a line break, any character |
| `"a".."f"` | one character in a range |
| `category("Lu")` | one character of a Unicode category |
| `A except B` | an `A` that is not also a `B` |
| `until "x"` | everything up to, but not including, `x` |
| `same(label)` | the same text that a label matched earlier |

`same` handles delimiters that the programmer chooses, such as Rust raw strings and C++ raw strings:

```ling
// r"…", r#"…"#, r##"…"##
token RawString = "r" marks:"#"* "\"" body:until("\"" same(marks)) "\"" same(marks)
                as text(body)

// R"tag( … )tag"
token CppRaw    = "R\"" tag:(letter | digit | "_")* "(" body:until(")" same(tag) "\"") ")" same(tag) "\""
                as text(body)
```

When several tokens match at the same place, the longest one wins. If two are the same length, an exact text such as `"while"` beats a token such as `Name`.

The lexer only looks for tokens that make sense at the current place in the grammar. That is why the following cases need no special work:

- In JavaScript, `/` starts a regular expression where a value is expected and divides where an operator is expected.
- In C++, Java and Rust, `List<List<Int>>` ends with two `>` rather than one `>>`.
- In a language with ranges, `1..5` is `1`, `..`, `5`, not `1.` and `.5`.

If a token cannot be described with patterns at all, scan it by hand:

```ling
token Heredoc = scan heredoc

fn heredoc(input: Cursor) -> text? {
  if not input.take("<<") { return none }
  let tag = input.take_while(c => c.is_letter())
  if tag == "" { return none }
  input.take_line()
  var body = ""
  while not input.at_end() {
    let line = input.take_line()
    if line.trim() == tag { return body }
    body = body + line + "\n"
  }
  fail "this text block is never closed; expected a line with only `{tag}`" at input.start
}
```

## Whitespace and comments

By default, Ling skips spaces, line breaks, `// line comments` and `/* block comments */` between any two pieces.

The first `skip` you write replaces all of those defaults, so list everything your language should ignore:

```ling
skip space
skip newline
skip "#" until newline             // Python-style comment
skip "/*" until "*/" "*/"          // block comment
skip nested "(*" "*)"              // block comment that can contain another one
```

Mark a comment as documentation to keep it. It is attached to the declaration after it, and appears in editor hovers and in generated documentation:

```ling
skip doc "///" until newline
```

Languages where line breaks or indentation matter use a [layout](layout.md).

## Keywords

Every word you write in quotes in a rule, such as `"while"`, becomes a keyword: programs cannot use it as a `Name`. There is no list to maintain.

Some languages have words that are only special in certain places. Mark those `soft`:

```ling
rule Stmt {
  Match = soft "match" value:Expr ":" arms:indented(MatchArm)   => Match(value, arms, exhaustive: false)
}
```

Now `match = 5` still works in the same language, as it does in Python.

To reserve a word before you use it:

```ling
reserve "yield", "async"
```

To make keywords ignore case, as in SQL or Pascal:

```ling
language Pascal {
  keywords: any_case
}
```

## Operators

An `operators` block goes inside a rule and lists the operators from **loosest to tightest**. Each line is one level:

```ling
rule Expr {
  Int   = value:Integer        => IntLit(value)
  Var   = name:Name            => Var(name)
  Group = "(" inner:Expr ")"   => inner

  operators {
    left   "||"
    left   "&&"
    none   "==", "!=", "<", "<=", ">", ">="
    left   "+", "-"
    left   "*", "/", "%"
    prefix "-", "!"
    right  "**"
  }
}
```

With this table `1 + 2 * 3` is `1 + (2 * 3)`, and `-2 ** 2` is `-(2 ** 2)`.

| Word | Example | Meaning |
|---|---|---|
| `left` | `-` | `a - b - c` is `(a - b) - c` |
| `right` | `=` | `a = b = c` is `a = (b = c)` |
| `none` | `<` | `a < b < c` is an error |
| `chain` | `<` | `a < b < c` is `a < b and b < c`, with `b` evaluated once |
| `prefix` | `!` | goes before its value |
| `postfix` | `?` | goes after its value |

**Meanings.** These symbols already have the obvious meaning:

| Symbols | Core nodes |
|---|---|
| `+` `-` `*` `/` `%` `**` | `Add` `Sub` `Mul` `Div` `Rem` `Pow` |
| `==` `!=` `<` `<=` `>` `>=` | `Eq` `Ne` `Lt` `Le` `Gt` `Ge` |
| `&&` `\|\|` `!` and `and` `or` `not` | `And` `Or` `Not` |
| `&` `\|` `^` `~` `<<` `>>` `>>>` | `BitAnd` `BitOr` `BitXor` `BitNot` `Shl` `Shr` `UShr` |
| `=` `+=` `-=` `*=` and so on | `Assign`, and `Update` with the matching operator |
| prefix `-` | `Neg` |

Use `=>` to choose another one, or to give a new symbol a meaning. A function works for anything more than a node name:

```ling
operators {
  right "="   => Assign
  right "??"  => Coalesce
  left  "|>"  => (value, function) => Call(function, [value])
  chain "<", "<=", "in" => (item, items) => Contains(items, item), "is" => Same
  left  "+"   => Add, "-" => Sub, "++" => Concat
  left  "/"   => Div, "//" => FloorDiv, "%" => Mod
  postfix "?" => Propagate
}
```

**Cases as operators.** Longer shapes can take a place in the table by name:

```ling
rule Expr {
  Choose = cond:Expr "?" yes:Expr ":" no:Expr   => If(cond, yes, no)
  Cast   = "(" type:Type ")" value:Expr         => Cast(value, type)
  Lambda = "\\" name:Name "->" body:Expr        => Lambda([Param(name)], body)

  operators {
    right  "="
    right  Choose
    left   "+", "-"
    prefix Cast, "-"
  }
}
```

A case that is not in the table follows two rules, which are nearly always what you want:

- If it **starts** with the rule itself (`callee:Expr "(" … ")"`, `object:Expr "." name:Name`), it binds tighter than every operator. `-a.b(c)` is `-(a.b(c))`.
- If it **ends** with the rule itself (`"\\" name:Name "->" body:Expr`), it reaches as far right as it can. `\x -> x + 1` is `\x -> (x + 1)`.

**Operators that programs declare.** In Haskell and Swift, a program can add operators with their own precedence. Point the table at the declaration:

```ling
rule Decl {
  Fixity = side:("infixl" | "infixr" | "infix") level:Integer names:Operator,+ end   => Nothing()
}
rule Expr {
  operators {
    declared Operator by Decl.Fixity   => (name, left, right) => Call(Var(name), [left, right])
  }
}
```

Ling reads the parts `side`, `level` and `names`. Declarations take effect in their whole scope, including lines above them, and are followed across imports.

## Tight rules

Between the pieces of a normal rule, whitespace and comments are skipped. In a `tight` rule nothing is skipped. This is how string interpolation is done:

```ling
tight rule Template = "\"" parts:TemplatePart* "\""     => Interpolate(parts)

tight rule TemplatePart {
  Hole = "{" value:Expr "}"                             => value
  Text = text:TemplateText                              => TextLit(text)
}
token TemplateText = (("\\" any) | (any except "\"" | "{"))+   as text(escapes: c)
```

`Expr` is a normal rule, so inside the hole spaces are allowed again, and the hole can hold any expression, including another template. There are no lexer modes to manage.

Text in a pattern is always taken literally, so `"{"` is just a brace. Only [helper code and messages](helpers.md#text) fill in `{…}`.

Use `~` when only one gap matters:

```ling
Call = callee:Expr ~ "(" args:Expr,* ")"     // f(x) is a call; f (x) is not
```

## Rules with parameters

A rule can take other rules as parameters:

```ling
rule Parens<X> = "(" inner:X ")"                                   => inner
rule Block<X>  = "{" items:X* "}"                                  => Block(items)

rule Stmt {
  If    = "if" cond:Parens<Expr> then:Block<Stmt>                  => If(cond, then)
}
rule Item {
  Class = "class" name:Name members:Block<Member>                  => Class(name, members.items)
}
```

## Conditions with `when`

A case can have a condition. If it is false, the case does not match:

```ling
rule Stmt {
  // C: `T * x;` declares x if T names a type, and multiplies otherwise
  Declare = type:Name "*" name:Name ";" when names_type(type)
          => Let(name, type: PointerType(TypeName(type)))
}
```

Conditions can use any [helper function](helpers.md) that returns `bool`, and these:

| Condition | True when |
|---|---|
| `names_type(name)` | the name is known to be a type here |
| `names_value(name)` | the name is known to be a variable or function here |
| `inside(Rule)` or `inside(Rule.Case)` | the text is inside that rule |
| `directly_inside(Rule.Case)` | as above, with no function in between |
| `setting("name")` | a compiler option is on |
| `at_line_start()` | nothing but blanks comes before this on the line |

When a grammar uses `names_type` or `names_value`, declarations are recorded while parsing, in the order they appear in the file. That matches the way C and C++ define it.

```ling
rule Expr {
  Await = "await" value:Expr when directly_inside(AsyncBody)   => Await(value)
  Var   = name:Name                                            => Var(name)
}
```

## Restrictions with `without`

Sometimes one shape must be excluded in one place. `without` takes cases or operators, separated by commas:

```ling
// Rust: `if x { … }` must not read `x { … }` as a struct literal
If      = "if" cond:(Expr without Expr.Record) then:Block        => If(cond, then)

// C: a comma in a call separates arguments
Call    = callee:Expr "(" args:list(Expr without ",", ",") ")"   => Call(callee, args)

// JavaScript: `for (x in xs)`
ForIn   = "for" "(" name:Name "in" source:Expr ")" body:Stmt     => ForEach(name, source, body)
ForInit = "for" "(" init:(Expr without "in") ";" cond:Expr ";" step:Expr ")" body:Stmt
        => Block([init, While(cond, body, step: step)])
```

The restriction ends inside brackets, so `if (Point { x: 1 }).x > 0 { … }` works.

## Ambiguity

A grammar is ambiguous when the same text can be read in two ways. The classic case:

```ling
rule Stmt {
  If     = "if" cond:Expr then:Stmt                            => If(cond, then)
  IfElse = "if" cond:Expr then:Stmt "else" otherwise:Stmt      => If(cond, then, otherwise)
}
```

In `if a if b x else y`, the `else` could belong to either `if`. Ling does not silently choose. `ling check` tries many short inputs and shows one that has two readings:

```text
Warning: this grammar can read the same text in two ways
   ╭─[tiny.ling:12:3]
12 │   If     = "if" cond:Expr then:Stmt
   │   ─┬
   │    ╰── Stmt.If and Stmt.IfElse both fit
───╯
  example: if a if b x else y
  reading 1: if a { if b { x } else { y } }
  reading 2: if a { if b { x } } else { y }
  help: put `prefer` before the case that should win
```

Resolve it with `prefer` or `avoid`, or by changing the grammar:

```ling
rule Stmt {
  avoid If = "if" cond:Expr then:Stmt                          => If(cond, then)
  IfElse   = "if" cond:Expr then:Stmt "else" otherwise:Stmt    => If(cond, then, otherwise)
}
```

A better habit is one case with an optional part. An optional or repeated part always takes as much as it can, so this version is not ambiguous:

```ling
If = "if" cond:Expr then:Stmt ("else" otherwise:Stmt)?         => If(cond, then, otherwise)
```

If two readings are still left while compiling a program, these steps apply in order:

1. Readings whose `when` condition is false are dropped.
2. The operator table decides.
3. `prefer` beats unmarked, and unmarked beats `avoid`.
4. If the readings give the same meaning, either is used.
5. Otherwise the case listed first wins, and the compiler you built prints a warning that names both cases, so that you can fix the grammar.

No tool can find every ambiguity in every grammar; that is a proven limit, not a missing feature. `ling check --deep` searches longer inputs.

For the few places where the meaning can only be decided once types are known, use [`attempt`](helpers.md#attempt) in a construct.

## Better syntax errors

By default a syntax error says what was expected:

```text
Error: expected `)` or `,`
   ╭─[main.tiny:3:15]
 3 │ print max(1, 2;
   │          ┬    ┬
   │          │    ╰── found `;`
   │          ╰─────── this `(` is still open
───╯
```

Add `else "…"` after a piece to use your own words:

```ling
Let = "let" name:Name else "a variable needs a name, as in `let age = 5;`"
      "=" else "a new variable needs a value, as in `let {name} = 5;`"
      value:Expr ";"
    => Let(name, value)
```

To recognise a common mistake, write a case for it with `=> fail`:

```ling
rule Stmt {
  avoid WrongEquals = "if" name:Name "=" value:Expr then:Block
    => fail "`=` changes a variable; use `==` to compare"
}
```

More in [diagnostics](diagnostics.md).

## Error recovery

After a syntax error the parser continues, so that one mistake gives one message and editor features keep working in half-typed files. This needs no setup: Ling uses the brackets, separators and repeated rules in your grammar to find a place to continue.

If recovery skips too much, name better stopping points:

```ling
recover Stmt at ";", "}", "fn", "let"
```

## What the parser can handle

- **Any context-free grammar**, including left-recursive and ambiguous ones. No grammar needs rewriting to suit the parser.
- **Speed.** The parts of a grammar that can be decided by looking at the next few tokens are parsed directly. The parser only follows several readings at once where the grammar needs it. `ling check --stats` lists those places.
- **Context.** `when`, `without`, `same`, `scan` and layouts cover what context-free grammars cannot express: C typedefs, Python indentation, Haskell layout, heredocs and raw strings.

**Next:** [Layout](layout.md) · [Meanings](meanings.md)
