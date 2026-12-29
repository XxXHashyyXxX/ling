# Guide: Haskell

> This guide shows how the language fits the design. It is ahead of the implementation; see [how far this version gets](../status.md#what-that-means-for-the-language-guides).

Haskell looks very different from the other languages here, but it is a good fit: its own compiler also translates everything to a small core language. The difficult parts are layout, laziness and type classes, and each is one setting. `do`, `where`, guards and list comprehensions are translations of a few lines.

## Settings

```ling
language Hask {
  files: "*.hs"
}

layout {
  style: offside
  opens_after: "where", "let", "do", "of"
  top_level: true
}
skip space
skip newline
skip "--" until newline
skip nested "{-" "-}"

names {
  variables: anywhere
  functions: anywhere
  namespaces: split
}

types {
  mode: inferred
  generics: dictionary
  subtyping: none
  polymorphic_values: true
  higher_kinded: true
  rank: any
  curry: true
  interfaces { implement: explicit, overlap: forbid, orphans: forbid, default_methods: true }

  type Int     = i64
  type Integer = bigint
  type Double  = f64
  type Char    = char
  type Bool    = bool

  literal integer: overloaded "fromInteger"
  literal decimal: overloaded "fromRational"
}

behavior {
  evaluation: lazy
  entry: "main"
  memory: gc
  errors: exceptions
  overflow: wrap
  tail_calls: always
  concurrency: green
}
```

`literal integer: overloaded "fromInteger"` gives `5` the type `Num a => a`. If nothing decides which type it is, the usual defaults apply: `defaults: Integer, Double`.

## Tokens

Names starting with a capital are constructors and types; others are variables.

```ling
token VarName  = (lower | "_") (ident_continue | "'")*
token ConName  = upper (ident_continue | "'")*
token Operator = OpChar+
token OpChar   = "!" | "#" | "$" | "%" | "&" | "*" | "+" | "." | "/" | "<" | "=" | ">" | "?" | "@" | "\\" | "^" | "|" | "-" | "~" | ":"
reserve "=", "->", "<-", "=>", "::", "|", "\\", "@", "~", ".."
```

## Declarations

```ling
rule Program = ("module" name:ModName exports:Exports? "where")? decls:aligned(Decl)      => Module(name, group(decls))

rule Decl {
  Signature = names:VarName,+ "::" type:SigType               => Seq(names.map(n => TypeSignature(n, type)))
  Equation  = name:VarName params:Pattern.Atom* body:Rhs
  Bind      = pattern:Pattern body:Rhs
  Data      = "data" name:ConName params:VarName* "=" variants:list(Constructor, "|", min: 1) deriving:Deriving?
            => Enum(name, variants, type_params: params.map(p => TypeParam(p)), derive: deriving)
  NewType   = "newtype" name:ConName params:VarName* "=" variant:Constructor deriving:Deriving?
            => NewType(name, variant, type_params: params.map(p => TypeParam(p)), derive: deriving)
  Class     = "class" context:Context? name:ConName param:VarName "where" members:aligned(Decl)
            => Interface(name, group(members), parents: context, type_params: [TypeParam(param)])
  Instance  = "instance" context:Context? class:ConName type:Type.Atom "where" members:aligned(Decl)
            => Implement(TypeName(class), type, group(members), where: context)
  Fixity    = side:("infixl" | "infixr" | "infix") level:Integer names:Operator,+         => Nothing()
}

rule Rhs {
  Plain  = "=" value:Expr ("where" decls:aligned(Decl))?
  Guards = guards:Guard+ ("where" decls:aligned(Decl))?
}
rule Guard = "|" cond:Expr "=" value:Expr
```

A function can have several equations. They have to be collected before they mean anything, which is what `group` does:

```ling
// length []     = 0
// length (x:xs) = 1 + length xs
fn group(decls: list<Decl>) -> list<Node> {
  let (equations, others) = decls.split_by(d => d is Decl.Equation)
  others + equations.group_by(e => e.name).entries().map((name, eqs) => {
    let count = eqs[0].params.length
    for e in eqs {
      if e.params.length != count {
        fail "every equation of `{name}` needs the same number of arguments" at e
          note "the first one has {count}" at eqs[0]
      }
    }
    let args = [fresh("arg") for _ in 0..count]
    Function(name, args.map(a => Param(a)),
      Match(TupleLit(args.map(a => Var(a))),
            eqs.map(e => Arm(TuplePattern(e.params), rhs(e.body)))))
  })
}

fn rhs(body: Rhs) -> Node {
  let value = match body {
    Rhs.Plain  => body.value
    Rhs.Guards => body.guards.reverse().fold(NextArm(), (rest, g) => If(g.cond, g.value, rest))
  }
  if body.decls is some(d) { LetRec(group(d), value) } else { value }
}
```

If no guard is true, Haskell goes on to the next equation. `NextArm()` is the Core node for that; it is allowed inside the arm of a `Match`.

`where` and `let` allow definitions that refer to each other:

```ling
construct LetRec(decls: list<Node>, body: Node) {
  scope { inside { for d in decls { declare d.name }; visit decls; visit body } }
  type  { infer_group(decls); infer(body) }
  lower { Block(decls, body) }
}
```

`infer_group` finds the types of definitions that use each other together, and then makes them generic.

## Expressions

```ling
rule Expr {
  Int      = value:Integer                                    => IntLit(value)
  Text     = value:String                                     => TextLit(value)
  Var      = name:VarName                                     => Var(name)
  Con      = name:ConName                                     => Var(name)
  Apply    = callee:Expr arg:Expr                             => Call(callee, [arg])
  Lambda   = "\\" params:Pattern.Atom+ "->" body:Expr         => Lambda(params.map(p => Param(p)), body)
  Let      = "let" decls:aligned(Decl) "in" body:Expr         => LetRec(group(decls), body)
  If       = "if" cond:Expr "then" yes:Expr "else" no:Expr    => If(cond, yes, no)
  Case     = "case" value:Expr "of" arms:aligned(Alt)         => Match(value, arms)
  Do       = "do" steps:aligned(Step)                         => DoBlock(steps)
  Comp     = "[" item:Expr "|" steps:Step,+ "]"               => list_comprehension(item, steps)
  Section1 = "(" left:Expr op:Operator ")"                    => Call(Var(op), [left])
  Section2 = "(" op:Operator right:Expr ")"                   => section_right(op, right)
  OpName   = "(" op:Operator ")"                              => Var(op)
  Typed    = value:Expr "::" type:SigType                     => Annotate(value, type)
  Group    = "(" inner:Expr ")"                               => inner

  operators {
    left  Typed
    declared Operator by Decl.Fixity                          => (op, a, b) => Call(Var(op), [a, b])
    left  Apply
  }
}

fn section_right(op: Name, right: Node) -> Node {
  let x = fresh("x")
  Lambda([Param(x)], Call(Var(op), [Var(x), right]))
}
```

`Apply` has no symbol between its parts. In the table it binds tighter than all operators, so `f x + g y` is `(f x) + (g y)`.

## `do`

```ling
rule Step {
  Bind  = pattern:Pattern "<-" value:Expr
  Let   = "let" decls:aligned(Decl)
  Value = value:Expr
}

construct DoBlock(steps: list<Step>) {
  lower {
    if not (steps.last() is some(Step.Value)) { fail "a `do` block must end with an expression" at steps.last() }
    let last = steps[steps.length - 1].value
    steps[..steps.length - 1].reverse().fold(last, (rest, s) => match s {
      Step.Bind  => Call(Var(">>="), [s.value, bind_function(s.pattern, rest)])
      Step.Let   => LetRec(group(s.decls), rest)
      Step.Value => Call(Var(">>"), [s.value, rest])
    })
  }
}

fn bind_function(pattern: Node, body: Node) -> Node {
  let x = fresh("x")
  Lambda([Param(x)], Match(Var(x), [
    Arm(pattern, body),
    Arm(AnyPattern(), Call(Var("fail"), [TextLit("pattern does not match")])),
  ]))
}
```

This works for every monad, because it is only calls. The second arm is left out when the pattern cannot fail.

## Input and output

`IO a` is a function that takes no arguments and is run at the edge of the program:

```ling
library {
  prelude "lib/Prelude.hs"
  type IO<T> = () -> T
  fn returnIO(x: T) -> IO<T>                       = Lambda([], x)
  fn bindIO(a: IO<A>, f: (A) -> IO<B>) -> IO<B>    = Lambda([], Call(Call(f, [Force(Call(a, []))]), []))
}
```

`Prelude.hs` defines `instance Monad IO` with these. The optimizer removes nearly all of the functions, so a loop in `IO` becomes a loop.

## Laziness

`evaluation: lazy` makes every argument and every `let` a thunk, unless Ling can show that the value will certainly be needed. You can help, as Haskell programmers do:

```ling
extend rule Pattern {
  Strict = "!" inner:Pattern                                  => StrictPattern(inner)
}
library {
  fn seq(a: A, b: B) -> B                          = Seq([Force(a), b])
}
```

`StrictPattern` is a construct that wraps `BindPattern` in a `Force`.

## Rewrite rules

GHC has a `RULES` pragma for library authors. In Ling this is the ordinary `optimize`:

```ling
optimize lists {
  stage: early
  `map $f (map $g $xs)`          => `map ($f . $g) $xs`
  `foldr $k $z (build $g)`       => `$g $k $z`
  `concat (map $f $xs)`          => `concatMap $f $xs`
}
```

No conditions are needed: in Haskell every function is pure. Say so with `behavior { pure: true }`.

## What is left

| Not covered | Comment |
|---|---|
| GHC's extensions | more than a hundred; `GADTs` and `TypeFamilies` need a `typeform` and work in the checker |
| `base` and Hackage packages | many depend on GHC-specific primitives |
| `Template Haskell` | needs GHC's syntax tree; [function macros](../reference/macros.md#function-macros) are similar |
| asynchronous exceptions, `STM` | the green thread runtime has the hooks; the library is not written |
| similar speed | GHC's optimizer for lazy code has had 30 years of work |

**See also:** [Layout](../reference/layout.md#offside-the-haskell-rule) · [Type classes](../reference/types.md#interfaces-traits-and-type-classes)
