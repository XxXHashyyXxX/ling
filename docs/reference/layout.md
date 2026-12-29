# Layout reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

Layout decides whether line breaks and indentation mean anything. Without a `layout` block they do not: programs are free-form, as in C, Java and Rust.

```ling
layout {
  style: lines
}
```

| Style | Line breaks | Indentation | Used by |
|---|---|---|---|
| `free` (default) | ignored | ignored | C, C++, Rust, Java |
| `lines` | end a statement | ignored | Go, Swift, Kotlin, Ruby, Lua-like languages |
| `semicolons` | can stand in for a missing `;` | ignored | JavaScript, TypeScript |
| `indent` | end a statement | makes blocks | Python, Nim |
| `offside` | start a new item when aligned | makes blocks after certain words | Haskell, F#, Elm |

The examples leave out `Expr`, which can be the one from the [first tutorial](../learn/first-language.md#the-complete-language).

## `lines`: one statement per line

```ling
language Notes

layout {
  style: lines
}

rule Program = Stmt*

rule Stmt {
  Let   = "let" name:Name "=" value:Expr end     => Let(name, value)
  Print = "print" value:Expr end                 => Print(value)
  While = "while" cond:Expr body:Block end       => While(cond, body)
}
rule Block = "{" body:Stmt* "}"                  => Block(body)
```

`end` matches the end of a statement: one or more line breaks, a `;`, the end of the file, or the point just before a closing `}`. So all of these are fine:

```text
let x = 1
let y = 2; print x + y

while x < 10 { print x }
```

Blank lines and lines with only a comment never count.

A line break does **not** end the statement when:

- it is inside `(…)` or `[…]`;
- the line ends with an operator, a comma, or an opening bracket;
- the next line starts with an operator that cannot start a statement, such as `.name` or `&& ready`.

Change these with settings:

```ling
layout {
  style: lines
  ignore_inside: "(", "[", "{"          // also ignore line breaks inside braces
  continue_after: operators, ","        // the default
  continue_before: ".", "?."            // only these may start a continued line
  continue_with: "\\"                   // a backslash joins lines, as in shell
}
```

To match a line break itself, for example in a file format, use `newline` instead of `end`.

## `semicolons`: optional semicolons

The grammar is written with `";"` everywhere, exactly like a language that requires them. Ling accepts a line break instead, where JavaScript would:

```ling
layout {
  style: semicolons
  never_split: "return", "break", "continue", "throw", "yield"
}

rule Stmt {
  Let    = "let" name:Name "=" value:Expr ";"    => Let(name, value)
  Return = "return" value:Expr? ";"              => Return(value)
}
```

A missing `;` is accepted when:

- the next token does not fit the grammar and is on a new line;
- the next token is `}`;
- the file ends.

`never_split` lists words that end their statement if a line break comes right after them. This gives the well-known JavaScript behaviour, in which

```js
return
  42
```

returns nothing. The compiler you build warns about unreachable values like this one.

For an operator that may not come after a line break, use a condition:

```ling
PostInc = target:Expr "++" when same_line()      => Update(target, Add, IntLit(1), result: old)
```

`same_line()` is true if there is no line break before the token that the condition follows.

## `indent`: blocks by indentation

```ling
language Snake

layout {
  style: indent
}

skip space
skip "#" until newline

rule Program = Stmt*

rule Stmt {
  Print = "print" "(" value:Expr ")" end                              => Print(value)
  If    = "if" cond:Expr ":" then:Suite ("else" ":" otherwise:Suite)?  => If(cond, then, otherwise)
  While = "while" cond:Expr ":" body:Suite                            => While(cond, body)
  Pass  = "pass" end                                                  => Nothing()
}

rule Suite {
  Block  = body:indented(Stmt)                                        => Seq(body)
  Inline = body:Stmt                                                  => body
}
```

`indented(Stmt)` matches a line break followed by one or more `Stmt` that are indented deeper than the current block. With the grammar above, both of these work:

```python
if x > 3:
    print("big")
    print("really big")
else: print("small")
```

Settings:

```ling
layout {
  style: indent
  tabs: error                    // error (default), or how many columns a tab counts for
  ignore_inside: "(", "[", "{"   // the default for this style
  continue_with: "\\"
}
```

Wrong indentation gives a message that shows both lines:

```text
Error: this line is not lined up with any block
   ╭─[main.snake:4:3]
 2 │     print("a")
   │     ┬
   │     ╰── this block is indented by 4
 4 │   print("b")
   │   ┬
   │   ╰── this line is indented by 2
───╯
```

## `offside`: the Haskell rule

Certain words open a block. If the next token is not `{`, its column sets the block's indentation. Lines that start in that column begin a new item, and lines further left close the block.

```ling
language MiniHaskell

layout {
  style: offside
  opens_after: "where", "let", "do", "of"
  top_level: true                 // the whole file is such a block
}

skip space
skip newline
skip "--" until newline
skip nested "{-" "-}"

rule Program = decls:aligned(Decl)

rule Expr {
  Let  = "let" decls:aligned(Decl) "in" body:Expr          => LetRec(decls, body)
  Case = "case" value:Expr "of" arms:aligned(Alt)          => Match(value, arms)
  Do   = "do" steps:aligned(Step)                          => DoBlock(steps)
}
```

`aligned(Decl)` matches either `{ decl; decl }` with explicit braces, or a block by column. A block also closes when the next token would otherwise be a syntax error, which is what lets `let x = 1 in x` fit on one line. In the Haskell report this is known as the `parse-error(t)` rule.

`LetRec` and `DoBlock` are not Core nodes. They are constructs written in the [Haskell guide](../languages/haskell.md).

## Mixing styles

A rule can choose its own layout, for languages that switch style in places:

```ling
rule Markup = "<" tag:Name ">" body:Raw "</" same(tag) ">"
  layout { style: free }          => ElementNode(tag, body)
```

`ElementNode` stands for a construct of your own.

## Your own layout

If none of the styles fits, change the token list before parsing. Each token has `kind`, `text`, `line`, `column` and `first_on_line`:

```ling
layout {
  style: custom columns
}

// Fixed-form source: anything after column 72 is a comment, and a mark in column 6 continues a line
fn columns(tokens: list<Token>) -> list<Token> {
  var result = []
  for t in tokens {
    if t.column > 72 { continue }
    if t.first_on_line and t.column == 1 and result.length > 0 {
      result.push(Token.end(at: t))
    }
    result.push(t)
  }
  return result
}
```

`Token.end` creates the token that `end` matches. `Token.open` and `Token.close` create the start and end of an `indented` block.

**Next:** [Meanings](meanings.md)
