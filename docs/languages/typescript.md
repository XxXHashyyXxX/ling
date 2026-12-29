# Guide: TypeScript

> This guide shows how the language fits the design. It is ahead of the implementation; see [how far this version gets](../status.md#what-that-means-for-the-language-guides).

TypeScript is JavaScript with a type system, and that is how it is defined here. The syntax takes a day. The type system is one of the most capable in everyday use, and takes the rest of the time.

## Settings

```ling
language Tessa extends "../javascript/javascript.ling" {
  files: "*.ts"
}

types {
  mode: gradual
  check_boundaries: false            // annotations have no effect while running
  generics: erase
  subtyping: structural
  variance: inferred
  empty: tracked                     // `strictNullChecks`
  narrowing: true

  type number  = f64
  type string  = text
  type boolean = bool
}
```

Everything in the [JavaScript guide](javascript.md) stays as it is, and its tests are run as well.

## Annotations

```ling
replace rule VarItem = name:Binding (":" type:Type)? ("=" value:Expr)?
replace rule Param   = name:Binding optional:"?"? (":" type:Type)? ("=" default:Expr)?
                     => Param(name, type: if optional { OptionType(type) } else { type }, default: default)

extend rule Stmt {
  Interface = "interface" name:Name generics:Generics? ("extends" parents:Type,+)? body:ObjectType
            => TypeAlias(name, extend_type(parents, body), type_params: generics, open: true)
  Alias     = "type" name:Name generics:Generics? "=" type:Type ";"
            => TypeAlias(name, type, type_params: generics)
  Enum      = const:"const"? "enum" name:Name "{" members:EnumMember,* "}"
            => Enum(name, members, base: f64)
}
extend rule Expr {
  As        = value:Expr "as" type:Type            => Annotate(value, type)
  Satisfies = value:Expr "satisfies" type:Type     => Satisfies(value, type)
  NonNull   = value:Expr "!" when same_line()      => Annotate(value, infer(value).without_empty())
}

construct Satisfies(value: Node, type: Type) {
  type  { let t = infer(value); require(t.is_subtype_of(type), "{t} does not satisfy {type}", at: value); t }
  lower { value }
}
```

`open: true` lets several declarations of an interface be joined into one.

`f<T>(x)` might be a call with a type argument or two comparisons. TypeScript decides by the token after `>`:

```ling
extend rule Expr {
  prefer TypedCall = callee:Expr "<" types:Type,+ ">" "(" args:Arg,* ")"   => Call(callee, args, type_args: types)
}
```

## Types

```ling
rule Type {
  Name     = name:Name args:TypeArgs?                       => type_reference(name, args)
  Object   = body:ObjectType
  Array    = item:Type "[" "]"                              => ListType(item)
  Tuple    = "[" items:Type,* "]"                           => TupleType(items)
  Literal  = value:(String | Integer | "true" | "false")    => LiteralType(value)
  Function = generics:Generics? "(" params:Param,* ")" "=>" result:Type
           => FunctionType(params.map(p => p.type), result)
  KeyOf    = "keyof" type:Type                              => KeyOf(type)
  Lookup   = type:Type "[" key:Type "]"                     => Lookup(type, key)
  Cond     = tested:Type "extends" against:Type "?" yes:Type ":" no:Type
           => Conditional(tested, against, yes, no)
  Infer    = "infer" name:Name                              => InferHole(name)
  Mapped   = "{" "[" key:Name "in" keys:Type "]" optional:"?"? ":" value:Type "}"
           => Mapped(key, keys, value, optional)
  Template = "`" parts:TypeTemplatePart* "`"                => TemplateType(parts)
  Group    = "(" inner:Type ")"                             => inner

  operators {
    left "|" => (a, b) => UnionType([a, b])
    left "&" => (a, b) => IntersectionType([a, b])
  }
}
```

## Types that calculate

Each of these is a [`typeform`](../reference/types.md#your-own-kind-of-type) with a `reduce` part. `reduce` runs when the arguments are known, and gives `self` to wait.

```ling
typeform KeyOf(type: Type) {
  reduce {
    if type.has_unknowns() { return self }
    UnionType(type.fields.map(f => LiteralType(f.name.text)))
  }
}

typeform Lookup(type: Type, key: Type) {
  reduce {
    match key {
      LiteralType(k)     => type.field(k)?.type ?? fail "{type} has no field `{k}`"
      UnionType(options) => UnionType(options.map(o => Lookup(type, o)))
      _                  => self
    }
  }
}

typeform Mapped(key: Name, keys: Type, value: Type, optional: bool) {
  reduce {
    match keys {
      UnionType(options) => RecordType(options.map(o => {
        let t = value.replace(TypeName(key), o)
        Field(name(o.value), if optional { OptionType(t) } else { t })
      }))
      LiteralType(_)     => Mapped(key, UnionType([keys]), value, optional)
      _                  => self
    }
  }
}
```

A conditional type with `infer`:

```ling
typeform InferHole(name: Name) { }

typeform Conditional(tested: Type, against: Type, yes: Type, no: Type) {
  reduce {
    if tested is UnionType(options) {
      return UnionType(options.map(o => Conditional(o, against, yes, no)))
    }
    if tested.has_unknowns() { return self }
    match match_holes(tested, against) {
      some(found) => found.entries().fold(yes, (t, (n, type)) => t.replace(TypeName(n), type))
      none        => no
    }
  }
}
```

`match_holes` compares two types and collects what stands in place of each `InferHole`. It is about 30 lines of ordinary helper code over `match`.

`TemplateType` is one more `typeform`, which joins literal types into longer ones.

With these, the usual library types work as written:

```ts
type Partial<T> = { [K in keyof T]?: T[K] };
type ReturnType<F> = F extends (...args: any) => infer R ? R : never;
type Getters<T> = { [K in keyof T as `get${Capitalize<K>}`]: () => T[K] };
```

The last one also needs `as` in `Mapped`: one more part, and one more line in `reduce`.

## Narrowing

`typeof x === "string"`, `x instanceof C`, `"key" in x`, `x === null` and truthiness narrow a variable. Fields that tell the members of a union apart do too:

```ts
type Shape = { kind: "circle"; r: number } | { kind: "square"; side: number };
function area(s: Shape) { return s.kind === "circle" ? Math.PI * s.r ** 2 : s.side ** 2; }
```

This works because `Eq` with a literal narrows the *object* when the field's type is a `LiteralType`. Functions that test types (`x is Dog`) use [`when_true`](../reference/types.md#narrowing).

## Only checking

To check without making a program, or to produce JavaScript, use a different output:

```ling
target {
  output: check_only                 // or source("js"), which removes the types
}
```

`source("js")` prints the syntax tree without the parts that `remove_types` names, and creates source maps:

```ling
format js {
  leave_out: Type, Stmt.Interface, Stmt.Alias, Generics
}
```

## What is left

| Not covered | Comment |
|---|---|
| exact agreement with `tsc` | the type system has no specification; `tsc` is the definition |
| inference for complicated generic calls | the order in which `tsc` looks at arguments can be observed in programs |
| `.d.ts` files of the DOM and npm packages | they parse, but use every feature of the type system |
| JSX | about 30 lines of grammar, in a file of its own |
| namespaces, decorators | two generations of decorators exist |

**See also:** [JavaScript](javascript.md) · [Types](../reference/types.md)
