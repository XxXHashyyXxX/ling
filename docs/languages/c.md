# Guide: C

> This guide shows how the language fits the design. It is ahead of the implementation; see [how far this version gets](../status.md#what-that-means-for-the-language-guides).

The grammar of C is small. Four things make it difficult: the preprocessor, declarations that are written inside out, names that change meaning if they are types, and precise rules for integers.

## Settings

```ling
language C {
  files: "*.c"
  command: "ccl"
}

use std.c.preprocessor

names {
  variables: after
  functions: after
  namespaces: values, tags, labels
}

types {
  mode: static
  annotate: functions, fields, variables
  subtyping: none
  empty: unchecked
  arithmetic: usual_conversions
  literal integer: c_literal_type

  type void     = unit
  type char     = i8
  type short    = i16
  type int      = i32
  type long     = c_long
  type float    = f32
  type double   = f64

  convert int -> double: implicit
  convert ptr<void> <-> ptr<T>: implicit
}

behavior {
  entry: "main"
  memory: manual
  errors: traps
  overflow: undefined
  overflow(unsigned): wrap
  divide_by_zero: undefined
  bounds: unchecked
  uninitialized: undefined
  argument_order: any
  truthiness: c
  strings: bytes
  objects: fixed { abi: c }
}

modules { style: headers }
```

`usual_conversions` is shown in full on the [types page](../reference/types.md#conversions). The type of a literal depends on its size and its ending:

```ling
token Integer = digits:("0x" hex_digit+ | digit+) suffix:(("u" | "U" | "l" | "L")*)    as int(digits)

fn c_literal_type(value: int, token: Token) -> Type {
  let s = token.suffix.lower()
  let options = match (s.contains("u"), s.contains("l")) {
    (true, true)   => [u64]
    (true, false)  => [u32, u64]
    (false, true)  => [i64]
    (false, false) => if token.text.starts_with("0") { [i32, u32, i64, u64] } else { [i32, i64] }
  }
  options.find(t => t.holds(value)) ?? fail "this number is too large" at token
}
```

## Declarators

In `int *(*handlers[10])(int)`, the name is in the middle and the type has to be read from the inside out. A declarator is therefore a function that wraps a type:

```ling
rule Declarator {
  Name     = name:Name
  Pointer  = "*" quals:Qualifier* inner:Declarator
  Array    = inner:Declarator "[" size:Expr? "]"
  Function = inner:Declarator "(" params:ParamDecl,* rest:("," "...")? ")"
  Group    = "(" inner:Declarator ")"
}

// Give a declarator its base type; get back the name and the full type
fn read_declarator(d: Declarator, base: Type) -> (Name, Type) {
  match d {
    Declarator.Name     => (d.name, base)
    Declarator.Group    => read_declarator(d.inner, base)
    Declarator.Pointer  => read_declarator(d.inner, PointerType(base, const: "const" in d.quals))
    Declarator.Array    => read_declarator(d.inner, ArrayType(base, array_size(d.size)))
    Declarator.Function => read_declarator(d.inner, FunctionType(d.params.map(param_type), base))
  }
}
```

The two "ends with itself" and "starts with itself" rules from [operators](../reference/grammar.md#operators) give `[]` and `()` priority over `*`, exactly as C does. Then a declaration of several variables is:

```ling
rule Declaration = base:TypeSpec items:InitDeclarator,* ";"
                 => Seq(items.map(i => declare_one(base, i)))
rule InitDeclarator = target:Declarator ("=" value:Initializer)?

fn declare_one(base: TypeSpec, item: InitDeclarator) -> Node {
  let (name, type) = read_declarator(item.target, base.type)
  match base.storage {
    "typedef" => TypeAlias(name, type)
    "static"  => Let(name, item.value, type: type, scope: module, visibility: file)
    "extern"  => Extern(name, [], result: type)
    _ if type is FunctionType(params, result) => Extern(name, params, result: result)
    _         => Let(name, item.value, type: type)
  }
}
```

## Names that are types

`T * x;` declares a pointer if `T` is a type, and multiplies otherwise. `(T)(x)` is a cast or a call. A condition on the rule for type names settles all such cases:

```ling
rule TypeSpec = storage:Storage? quals:Qualifier* base:BaseType quals2:Qualifier*

rule BaseType {
  Builtin = words:("void" | "char" | "short" | "int" | "long" | "float" | "double" | "signed" | "unsigned")+
          => builtin_type(words)
  Struct  = "struct" name:Name                               => TypeName(name, in: tags)
  Define  = "struct" name:Name? "{" fields:FieldDecl* "}"    => struct_type(name, fields)
  Typedef = name:Name when names_type(name)                  => TypeName(name)
}

rule Expr {
  Var     = name:Name when not names_type(name)              => Var(name)
  Cast    = "(" type:TypeSpec stars:AbstractDeclarator? ")" value:Expr
          => Cast(value, abstract_type(type, stars))
}
```

`when names_type` makes Ling record declarations while it reads the file from top to bottom. This includes scopes, so a local variable that hides a typedef works.

`builtin_type` turns `unsigned long int`, in any order, into a type:

```ling
fn builtin_type(words: list<text>) -> Type {
  let unsigned = "unsigned" in words
  let longs    = words.filter(w => w == "long").length
  if "double" in words { return if longs > 0 { f128 } else { f64 } }
  if "float" in words { return f32 }
  if "void" in words { return unit }
  if "char" in words { return if unsigned { u8 } else { i8 } }
  if "short" in words { return if unsigned { u16 } else { i16 } }
  if longs > 1 { return if unsigned { u64 } else { i64 } }
  if longs == 1 { return if unsigned { c_ulong } else { c_long } }
  if unsigned { u32 } else { i32 }
}
```

`long double` is `f128` here for simplicity. On x86-64 Linux it is an 80-bit type.

## Statements and expressions

```ling
rule Stmt {
  Block  = "{" body:(Declaration | Stmt)* "}"                         => Block(body)
  If     = "if" "(" cond:Expr ")" then:Stmt ("else" otherwise:Stmt)?  => If(cond, then, otherwise)
  While  = "while" "(" cond:Expr ")" body:Stmt                        => While(cond, body)
  Do     = "do" body:Stmt "while" "(" cond:Expr ")" ";"               => DoWhile(body, cond)
  For    = "for" "(" init:(Declaration | Stmt.Expr) cond:Expr? ";" step:Expr? ")" body:Stmt
         => Block([init, While(cond ?? BoolLit(true), body, step: step)])
  Switch = "switch" "(" value:Expr ")" body:Stmt                      => Switch(value, [body], fallthrough: true)
  Case   = "case" value:Expr ":" next:Stmt                            => Case([StaticEval(value)], next)
  Other  = "default" ":" next:Stmt                                    => Default(next)
  Goto   = "goto" name:Name ";"                                       => Goto(name)
  Label  = name:Name ":" next:Stmt                                    => Seq([Label(name), next])
  Break  = "break" ";"                                                => Break()
  Next   = "continue" ";"                                             => Continue()
  Return = "return" value:Expr? ";"                                   => Return(value)
  Expr   = value:Expr? ";"                                            => value ?? Nothing()
}
```

In C, `case` is a label that can be anywhere inside the `switch`, even inside a loop (known as Duff's device). `Switch` with `fallthrough: true` therefore accepts `Case` at any depth.

```ling
rule Expr {
  Size    = "sizeof" "(" type:TypeSpec stars:AbstractDeclarator? ")"  => SizeOf(abstract_type(type, stars))
  Index   = object:Expr "[" index:Expr "]"                            => Index(object, index)
  Call    = callee:Expr "(" args:list(Expr without ",", ",") ")"      => Call(callee, args)
  Get     = object:Expr "." name:Name                                 => Get(object, name)
  Arrow   = object:Expr "->" name:Name                                => Get(Deref(object), name)

  operators {
    left    "," => (a, b) => Seq([a, b])
    right   "=", "+=", "-=", "*=", "/=", "%=", "<<=", ">>=", "&=", "^=", "|="
    right   Choose
    left    "||"
    left    "&&"
    left    "|"
    left    "^"
    left    "&"
    left    "==", "!="
    left    "<", ">", "<=", ">="
    left    "<<", ">>"
    left    "+", "-"
    left    "*", "/", "%"
    prefix  "!", "~", "-", "*" => Deref, "&" => AddressOf, Cast, "++" => pre_add, "--" => pre_sub
    postfix "++" => post_add, "--" => post_sub
  }
  Choose  = cond:Expr "?" yes:Expr ":" no:Expr                        => If(cond, yes, no)
}

fn pre_add(x: Node) -> Node  = Update(x, Add, IntLit(1))
fn pre_sub(x: Node) -> Node  = Update(x, Sub, IntLit(1))
fn post_add(x: Node) -> Node = Update(x, Add, IntLit(1), result: old)
fn post_sub(x: Node) -> Node = Update(x, Sub, IntLit(1), result: old)
```

With pointers, `Add`, `Sub` and `Index` count in items, not bytes, because their type rules know `ptr<T>`. Arrays turn into pointers where C says so: `types { convert array<T, n> -> ptr<T>: implicit }`.

## An optimization that only C needs

```ling
optimize c_library {
  stage: early
  `printf("%s\n", $s)`      => `puts($s)`         when unused(call)
  `strlen($s)`              => `${IntLit(known_length(s))}`     when constant(s) is some(_)
}

fn known_length(s: Node) -> int = (constant(s) ?? "").length
```

`call` is the whole expression that matched; `unused(call)` is true if its result is not used, because `printf` and `puts` give back different numbers. In practice LLVM already knows both of these rules. Write your own for *your* libraries.

## What is left

| Not covered | Comment |
|---|---|
| `long double` on x86 | needs LLVM's `x86_fp80`, through a `typeform` |
| compiler extensions (`__attribute__`, statement expressions) | needed for system headers; about 40 of them for glibc |
| K&R-style function definitions | one more case, if you need it |
| bit-field layout on Windows | set `abi: msvc` |
| proof of conformance | the preprocessor and the conversions are the usual sources of trouble |

**See also:** [C++](cpp.md) · [Backend](../reference/backend.md)
