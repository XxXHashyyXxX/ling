# Guide: Rust

> This guide shows how the language fits the design. It is ahead of the implementation; see [how far this version gets](../status.md#what-that-means-for-the-language-guides).

Rust's grammar is regular, and its ideas are close to Ling's Core. The interesting parts are ownership, traits and macros, all of which are settings.

## Settings

```ling
language Rusty {
  files: "*.rs"
}

names {
  variables: after
  functions: anywhere
  namespaces: split
  unused: warn
  visibility { default: module, pub: everywhere, pub_crate: package }
}

types {
  mode: static
  generics: specialize
  subtyping: none                      // lifetimes have their own subtyping
  empty: tracked
  literal integer: i32
  literal decimal: f64
  interfaces {
    implement: explicit
    overlap: forbid
    orphans: forbid
    associated_types: true
  }
  operators {
    Add: Add.add, Sub: Sub.sub, Mul: Mul.mul, Div: Div.div, Neg: Neg.neg
    Eq: PartialEq.eq, Lt: PartialOrd.lt
    Index: Index.index, Deref: Deref.deref
  }
}

option release: bool = false      "optimize, and let numbers wrap around"

behavior {
  entry: "main"
  memory: owned { copy: "Copy", drop: "Drop", borrow_check: flow }
  errors: results
  overflow: if release { wrap } else { trap }
  concurrency: threads
  share_check: "Send", "Sync"
}

macros { hygiene: locals, order: textual }
```

In `operators`, the left side is a Core node and the right side is a trait and method in the program.

## Items

```ling
rule Program = items:Item*

rule Item {
  Fn     = vis:Vis? const:"const"? async:"async"? unsafe:"unsafe"? "fn" name:Name generics:Generics?
           "(" params:FnParam,* ")" ("->" result:Type)? where:Where? body:Block
         => Function(name, params, body, result: result, type_params: generics,
                     const: const, async: async, visibility: vis)
  Struct = vis:Vis? "struct" name:Name generics:Generics? "{" fields:list(FieldDecl, ",", trailing: allow) "}"
         => Struct(name, fields, type_params: generics, visibility: vis)
  Tuple  = vis:Vis? "struct" name:Name generics:Generics? "(" types:Type,* ")" ";"
         => Struct(name, tuple_fields(types), type_params: generics, visibility: vis)
  Enum   = vis:Vis? "enum" name:Name generics:Generics? "{" variants:list(Variant, ",", trailing: allow) "}"
         => Enum(name, variants, type_params: generics)
  Trait  = vis:Vis? "trait" name:Name generics:Generics? (":" parents:Bounds)? "{" members:TraitItem* "}"
         => Interface(name, members, parents: parents, type_params: generics)
  Impl   = "impl" generics:Generics? trait:Type "for" type:Type where:Where? "{" members:ImplItem* "}"
         => Implement(trait, type, members, type_params: generics, where: where)
  Own    = "impl" generics:Generics? type:Type "{" members:ImplItem* "}"
         => Extend(type, members, type_params: generics)
  Mod    = vis:Vis? "mod" name:Name "{" items:Item* "}"      => Module(name, items)
  Macro  = "macro_rules" "!" name:Name "{" arms:list(MacroArmDecl, ";", trailing: allow) "}"
         => MacroRules(name, arms)
}

rule Generics = "<" items:GenericParam,* ">"                 => items
rule GenericParam {
  Lifetime = name:Lifetime (":" bounds:list(Lifetime, "+"))? => LifetimeParam(name, bounds: bounds)
  Type     = name:Name (":" bounds:Bounds)? ("=" default:Type)?  => TypeParam(name, bounds: bounds, default: default)
  Const    = "const" name:Name ":" type:Type                 => ConstParam(name, type)
}
token Lifetime = "'" name:(ident_start ident_continue*) !"'"  as text(name)
```

`!"'"` keeps the lifetime `'a` apart from the character `'a'`.

## Types

```ling
rule Type {
  Path     = path:list(Name, "::", min: 1) args:TypeArgs?    => path_type(path, args)
  Ref      = "&" lifetime:Lifetime? mutable:"mut"? item:Type => RefType(item, mutable: mutable, lifetime: lifetime)
  Pointer  = "*" kind:("const" | "mut") item:Type            => PointerType(item, const: kind == "const")
  Slice    = "[" item:Type "]"                               => AppliedType(TypeName("slice"), [item])
  Array    = "[" item:Type ";" size:Expr "]"                 => ArrayType(item, StaticEval(size))
  Tuple    = "(" items:list(Type, ",", trailing: allow) ")"  => TupleType(items)
  Dyn      = "dyn" bounds:Bounds                             => DynType(bounds)
  Impl     = "impl" bounds:Bounds                            => ImplType(bounds)
  Never    = "!"                                             => NeverType()
  Infer    = "_"                                             => InferType()
}
```

Lifetimes that are left out are added by a short helper that follows the published rules: each reference among the parameters gets its own; if there is only one, or there is a `&self`, the result uses that.

## Expressions

```ling
rule Expr {
  Record = path:Type "{" fields:Init,* (".." base:Expr)? "}"              => RecordLit(path, fields, base: base)
  Call   = callee:Expr "(" args:list(Expr, ",", trailing: allow) ")"      => Call(callee, args)
  Get    = object:Expr "." name:Name                                      => Get(object, name)
  Await  = value:Expr "." "await"                                         => Await(value)
  If     = "if" cond:Cond then:Block ("else" otherwise:(Block | Expr.If))? => If(cond, then, otherwise)
  IfLet  = "if" "let" pattern:Pattern "=" value:Cond then:Block ("else" otherwise:(Block | Expr.If | Expr.IfLet))?
         => Match(value, [Arm(pattern, then), Arm(AnyPattern(), otherwise ?? Unit())])
  Match  = "match" value:Cond "{" arms:MatchArm* "}"                      => Match(value, arms)
  Loop   = (label:Lifetime ":")? "loop" body:Block                        => Loop(body, label: label)
  Move   = move:"move"? "|" params:ClosureParam,* "|" body:Expr
         => Lambda(params, body, capture: if move { move } else { auto })
  Unsafe = "unsafe" body:Block                                            => Unsafe(body)
  Macro  = name:Name "!" (tokens:("(" balanced ")" | "[" balanced "]" | "{" balanced "}"))
         => MacroCall(name, tokens)

  operators {
    right   "=", "+=", "-=", "*=", "/="
    none    "..", "..=" => (a, b) => Range(a, b, inclusive: true)
    left    "||"
    left    "&&"
    none    "==", "!=", "<", ">", "<=", ">="
    left    "|"
    left    "^"
    left    "&"
    left    "<<", ">>"
    left    "+", "-"
    left    "*", "/", "%"
    left    As
    prefix  "-", "!", "*" => Deref, Borrow
    postfix "?" => Propagate
  }
  As     = value:Expr "as" type:Type                                      => Cast(value, type)
  Borrow = "&" mutable:"mut"? value:Expr                                  => Borrow(value, mutable: mutable)
}
rule Cond = value:(Expr without Expr.Record)
```

`move` is passed as the value `move` of `capture:`; `mutable:"mut"?` is on or off, as always.

## Ownership

`memory: owned` gives you moving, borrowing, dropping and the borrow checker. Values are moved unless their type implements the trait that `copy:` names. `borrow_check: flow` ends a borrow at its last use, as Rust has done since 2018:

```rust
let mut v = vec![1, 2, 3];
let first = &v[0];
v.push(4);
println!("{first}");
```

```text
Error: cannot change `v` while it is borrowed
   ╭─[main.rs:3:1]
 2 │ let first = &v[0];
   │             ┬
   │             ╰── borrowed here
 3 │ v.push(4);
   │ ────┬────
   │     ╰── changed here
 4 │ println!("{first}");
   │            ──┬──
   │              ╰── but the borrow is still needed here
───╯
```

You can add rules, because the checker is available to an [analysis](../reference/checks.md#analyses) as `borrows(f)`:

```ling
check no_lock_across_await(f: Function) {
  for a in f.find(Await) {
    for b in borrows(f).active_at(a) {
      if type_of(b.owner) is AppliedType(TypeName("MutexGuard"), _) {
        warn "this lock is still held while waiting" at a note "locked here" at b.owner
      }
    }
  }
}
```

## Traits

`Interface` and `Implement` with the settings above give associated types, default methods, generic traits and trait objects. Bounds such as `T: Iterator<Item = u32>` are ordinary types:

```ling
rule Bounds = items:list(Bound, "+", min: 1)                 => items
rule Bound  = maybe:"?"? path:Type                           => if maybe { OptionalBound(path) } else { path }
```

`OptionalBound` (for `?Sized`) is a small construct of this definition.

`#[derive(…)]` uses [`derive`](../reference/types.md#interfaces-traits-and-type-classes):

```ling
types {
  derive Clone: derive_clone
}
fn derive_clone(type: Type) -> Node =
  Implement(TypeName("Clone"), type, [
    Method(name("clone"), [], RecordLit(type,
      type.fields.map(f => FieldInit(f.name, Call(Get(Get(Self(), f.name), "clone"), [])))))
  ])
```

## Macros

`macro_rules!` corresponds directly to `MacroRules`. The kinds of fragments get their Rust names with a table:

```ling
macros {
  fragments: map {
    "expr": Expr, "ty": Type, "ident": Name, "pat": Pattern, "stmt": Stmt,
    "block": Block, "item": Item, "tt": balanced_one, "literal": Literal, "lifetime": Lifetime
  }
}
```

Existing procedural macros are Rust programs that use the compiler's own library. They need a complete Rust compiler and are out of reach at first.

## What is left

| Not covered | Comment |
|---|---|
| the trait solver in full | cycles through associated types and higher-ranked bounds behave slightly differently |
| `core` and `std` | they use unstable features and about 200 compiler intrinsics |
| crates | reading `Cargo.toml` and existing compiled crates; the binary format of rustc is not stable |
| lints | hundreds of them, each a small `check` |

**See also:** [Memory](../reference/behavior.md#owned) · [Macros](../reference/macros.md)
