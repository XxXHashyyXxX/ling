# Guide: Java

> This guide shows how the language fits the design. It is ahead of the implementation; see [how far this version gets](../status.md#what-that-means-for-the-language-guides).

Java's syntax is close to C, its semantics are strict and well specified, and nearly all of it is in Core. The compiler you get makes native programs through LLVM. It does **not** make or load `.class` files.

## Settings

```ling
language Javan {
  files: "*.java"
}

names {
  overloads: by_type
  rank: java_rank
  shadowing: forbid
  shadowing(fields): allow
  visibility {
    default: package
    public: everywhere
    protected: class_and_children
    private: class
  }
}

types {
  mode: static
  generics: erase
  subtyping: nominal
  variance: declared
  empty: everywhere

  type boolean = bool
  type byte    = i8
  type short   = i16
  type char    = u16
  type int     = i32
  type long    = i64
  type float   = f32
  type double  = f64
  type void    = unit
  type String  = text

  literal integer: int
  literal decimal: double

  convert byte -> short -> int -> long -> float -> double: implicit
  convert char -> int: implicit
  convert int <-> Integer: implicit
  convert boolean <-> Boolean: implicit
}

behavior {
  entry: java_main                 // a helper that finds `public static void main`
  memory: gc
  errors: exceptions { checked: true, base: "Throwable", stack_traces: true }
  overflow: wrap
  divide_by_zero: throw
  strings: utf16
  equality: identity
  concurrency: threads
  tail_calls: allow
}

modules { style: packages, path_separator: ".", search: "src" }
```

`java_rank` is the example on the [names page](../reference/names.md#overloading): first without boxing, then with.

## Declarations

```ling
rule Program = package:Package? imports:Import* types:TypeDecl*     => Module(package, imports + types)
rule Package = "package" path:list(Name, ".", min: 1) ";"           => path
rule Import {
  One    = "import" path:list(Name, ".", min: 2) ";"                => Import(path)
  All    = "import" path:list(Name, ".", min: 1) "." "*" ";"        => Import(path, all: true)
  Static = "import" "static" path:list(Name, ".", min: 2) ";"       => Import(path, static: true)
}

rule TypeDecl {
  Class = mods:Modifier* "class" name:Name generics:Generics? ("extends" parent:Type)?
          ("implements" interfaces:Type,+)? "{" members:Member* "}"
        => Class(name, members, parents: [parent], interfaces: interfaces, type_params: generics,
                 abstract: "abstract" in mods, final: "final" in mods, visibility: access(mods))
  Interface = mods:Modifier* "interface" name:Name generics:Generics? ("extends" parents:Type,+)?
              "{" members:Member* "}"
        => Interface(name, members, parents: parents, type_params: generics)
  Enum  = mods:Modifier* "enum" name:Name "{" values:EnumValue,* (";" members:Member*)? "}"
        => EnumClass(name, values, members)
  Record = mods:Modifier* "record" name:Name "(" fields:ParamDecl,* ")" "{" members:Member* "}"
        => record_class(name, fields, members)
}

rule Member {
  Field  = mods:Modifier* type:Type items:FieldItem,+ ";"
         => Seq(items.map(i => Field(i.name, type, default: i.value, static: "static" in mods,
                                     mutable: not ("final" in mods), visibility: access(mods))))
  Method = mods:Modifier* generics:Generics? result:Type name:Name "(" params:ParamDecl,* ")"
           ("throws" throws:Type,+)? body:(Block | ";")
         => Method(name, params, body, result: result, type_params: generics, throws: throws,
                   static: "static" in mods, abstract: "abstract" in mods, final: "final" in mods,
                   virtual: not ("static" in mods or "private" in mods), visibility: access(mods))
  Init   = mods:Modifier* name:Name "(" params:ParamDecl,* ")" ("throws" throws:Type,+)? body:Block
         => Constructor(params, body, throws: throws, visibility: access(mods))
  Static = "static" body:Block                                      => StaticInit(body)
  Nested = item:TypeDecl
}
rule Modifier = word:("public" | "protected" | "private" | "static" | "final" | "abstract" | "synchronized" | "default")
              => word

fn access(mods: list<text>) -> text = mods.find(m => m in ["public", "protected", "private"]) ?? "default"
```

A record is a class with fields, a constructor, and three methods:

```ling
fn record_class(name: Name, fields: list<Node>, members: list<Node>) -> Node =
  Class(name,
    fields.map(f => Field(f.name, f.type, mutable: false, visibility: "private"))
    + fields.map(f => Method(f.name, [], Get(Self(), f.name), result: f.type))
    + [Constructor(fields, Seq(fields.map(f => Assign(Get(Self(), f.name), Var(f.name)))))]
    + [derived_equals(fields), derived_hash(fields), derived_to_string(name, fields)]
    + members,
    final: true)
```

`EnumClass`, `StaticInit`, and the `derived_…` functions are written in the same way.

## Statements and expressions

Most are the same as in C, and can be shared: `use std.c.expressions`. Specific to Java:

```ling
extend rule Expr {
  New     = "new" type:Type "(" args:Expr,* ")"                     => New(type, args)
  Anon    = "new" type:Type "(" args:Expr,* ")" "{" members:Member* "}"
          => New(anonymous_class(type, members), args)
  Test    = value:Expr "instanceof" type:Type name:Name?            => TypeTest(value, type, bind: name)
  Lambda  = (params:Name | "(" params:LambdaParam,* ")") "->" body:(Block | Expr)
          => Lambda(params, body)
  MethRef = type:Expr "::" name:(Name | "new")                      => method_reference(type, name)
  Same    = left:Expr "==" right:Expr                               => Same(left, right)
}

rule Stmt {
  Sync    = "synchronized" "(" object:Expr ")" body:Block           => Lock(object, body)
  Try     = "try" ("(" resources:Resource,+ ")")? body:Block catches:CatchClause* ("finally" finally:Block)?
          => try_with(resources, body, catches, finally)
  ForEach = "for" "(" type:Type name:Name ":" source:Expr ")" body:Stmt
          => ForEach(name, source, body)
}
rule CatchClause = "catch" "(" types:list(Type, "|", min: 1) name:Name ")" body:Block
                 => Catch(body, name: name, type: UnionType(types))
```

**Lambdas and interfaces.** Java has no function types. A lambda takes on the type of the interface that is expected:

```ling
types {
  convert_lambda: (f, wanted) => match single_method(wanted) {
    some(m) => Implement(wanted, f.type, [Method(m.name, f.params, f.body)])
    none    => fail "{wanted} has more than one method, so a lambda cannot stand for it" at f
  }
}
fn single_method(t: Type) -> Method? {
  let open = t.methods.filter(m => m.abstract)
  if open.length == 1 { some(open[0]) } else { none }
}
```

**Text.** `+` with a text on either side turns the other side into text:

```ling
types {
  convert any -> String: (x) => Call(Var("String.valueOf"), [x])   when inside_operator(Add)
}
```

## Generics

`generics: erase` keeps one copy of the code, with values of type `T` stored as references. Ling inserts the casts and the bridge methods. Wildcards are types with bounds:

```ling
rule TypeArg {
  Any     = "?"                                                     => Wildcard()
  Extends = "?" "extends" bound:Type                                => Wildcard(upper: bound)
  Super   = "?" "super" bound:Type                                  => Wildcard(lower: bound)
  Plain   = type:Type
}
typeform Wildcard(upper: Type?, lower: Type?) {
  accepts(other) {
    (upper == none or other.is_subtype_of(upper)) and (lower == none or lower.is_subtype_of(other))
  }
}
```

## Checked exceptions

`checked: true` works out what each body can throw, compares it with `throws`, and reports what is missing. `RuntimeException` and `Error` are excluded in a function:

```ling
behavior {
  errors: exceptions { checked: (t) => not (t.is_subtype_of(RuntimeException) or t.is_subtype_of(Error)) }
}
```

## Definite assignment

The Java specification has a chapter on variables that must have a value before use, and on `final` variables that must get one exactly once. `uninitialized: forbid` covers the first. The second is a [check](../reference/checks.md#analyses) of about ten lines.

## What is left

| Not covered | Comment |
|---|---|
| the class library | `java.lang`, `java.util` and so on; parts of OpenJDK can be compiled, within its license |
| `.class` and `.jar` files | would need a bytecode reader |
| loading classes while running | `eval: on` provides the mechanism |
| reflection | `std.runtime.reflect` covers reading; `Proxy` does not work |
| the memory model | `volatile` is `Atomic` with `order: sequential`; `final` field guarantees need care |

**See also:** [JavaScript](javascript.md) · [Generics](../reference/types.md#generics)
