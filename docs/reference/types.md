# Types reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

Every Core node already has a type rule: `If` needs a yes/no condition, `Call` needs matching arguments, and so on. The `types` block tells Ling which types your language has and how strict it is.

**Contents:** [Defaults](#defaults) · [Modes](#modes) · [Naming types](#naming-types) · [Machine types](#machine-types) · [Writing types in programs](#writing-types-in-programs) · [Conversions](#conversions) · [Generics](#generics) · [Subtypes](#subtypes) · [Interfaces and type classes](#interfaces-traits-and-type-classes) · [Overloading](#operator-overloading) · [Empty values](#empty-values) · [Narrowing](#narrowing) · [Your own kind of type](#your-own-kind-of-type) · [Typing functions](#typing-functions)

## Defaults

Without a `types` block you get type inference and these types:

```ling
types {
  mode: inferred
  type Int   = i64
  type Float = f64
  type Bool  = bool
  type Text  = text
  literal integer: Int
  literal decimal: Float
}
```

Programs need no type annotations, and mistakes are still found before the program runs:

```text
Error: cannot add Int and Text
   ╭─[main.tiny:2:7]
 2 │ print 1 + "a";
   │       ┬ ─ ─┬─
   │       │    ╰─── this is Text
   │       ╰──────── this is Int
───╯
```

## Modes

| Mode | Annotations | Mistakes found | Like |
|---|---|---|---|
| `inferred` | optional everywhere | at compile time | Haskell, OCaml |
| `static` | required on functions and fields, optional on local variables | at compile time | C, Java, Rust, C++ |
| `gradual` | optional; missing means "anything" | where types are given; the rest while running, if `check_boundaries` is on | TypeScript, typed Python |
| `dynamic` | none | while running | Python, JavaScript |

```ling
types {
  mode: static
  annotate: functions, fields      // the default for `static`; add `variables` to require them there too
}
```

In `dynamic` mode, values carry their type with them. Small integers, floats, booleans and the empty value are stored directly in a 64-bit word, and everything else is a pointer. Ling still infers types where it can and uses plain machine code there.

`gradual` mode has two kinds:

```ling
types {
  mode: gradual
  check_boundaries: false     // TypeScript: annotations are erased
  // check_boundaries: true   // values are checked where untyped code meets typed code
}
```

## Naming types

`type Name = machine type` gives your language a type:

```ling
types {
  mode: static

  type int    = i32
  type long   = i64
  type char   = u16
  type double = f64
  type String = text
  type void   = unit

  type List<T>   = list<T>
  type Map<K, V> = map<K, V>
  type Maybe<T>  = option<T>

  literal integer: int
  literal decimal: double
}
```

The names on the left exist in programs; those on the right belong to Ling. A program can only use the ones you name.

For type classes, a literal can be a call of a function: `literal integer: overloaded "fromInteger"`, together with `defaults: Integer, Double` for literals that nothing else decides.

A literal can adapt to its context (`let x: long = 5`). With `literal integer: int, fixed`, it cannot.

## Machine types

| Types | What they are |
|---|---|
| `i8` `i16` `i32` `i64` `i128`, `u8` … `u128` | whole numbers; any width such as `i24` also works |
| `isize` `usize` | whole numbers as wide as a pointer |
| `f16` `f32` `f64` `f128` | binary floating point |
| `bigint` | whole numbers without a limit |
| `decimal` | exact decimal numbers, for money |
| `bool` `char` `text` `bytes` | yes/no, one character, text, raw bytes |
| `unit` | the type with one value |
| `never` | the type of code that does not finish |
| `any` | any value, with its type attached |
| `list<T>` `map<K, V>` `set<T>` | growable collections |
| `array<T, n>` `slice<T>` | fixed-size array; a view of part of one |
| `simd<T, n>` | a vector register |
| `option<T>` `result<T, E>` | possibly empty; possibly an error |
| `ptr<T>` | a raw pointer |
| `cstring` | text for C functions, ended by a zero byte |
| `task<T>` `channel<T>` | results of async code; channels |
| `c_int` `c_long` `c_size` and others | whatever the C compiler uses on the target |

## Writing types in programs

A rule for types, with [type nodes](core.md#type-nodes) as its meaning:

```ling
rule Type {
  Named    = name:Name                                 => TypeName(name)
  Generic  = base:Name "<" args:Type,+ ">"             => AppliedType(TypeName(base), args)
  List     = "[" item:Type "]"                         => ListType(item)
  Optional = inner:Type "?"                            => OptionType(inner)
  Function = "(" params:Type,* ")" "->" result:Type    => FunctionType(params, result)
}
```

Then use it where types may appear:

```ling
rule Stmt {
  Let = "let" name:Name (":" type:Type)? "=" value:Expr ";"   => Let(name, value, type: type)
}
```

C declarations are written "inside out" (`int *(*f)(int)`). The [C guide](../languages/c.md#declarators) shows how to read them.

## Conversions

Nothing converts by itself unless you allow it:

```ling
types {
  convert Int -> Float: implicit          // 1 + 2.5 works
  convert Float -> Int: explicit          // only with a Cast
  convert i32 -> i64 -> f64: implicit     // a chain
  convert int <-> Integer: implicit       // in both directions
  convert Int -> Text: (n) => Interpolate([n])   // implicit, using your own code
  convert Int -> Text: (n) => Interpolate([n])   when inside_operator(Add)   // only next to a `+`
}
```

In languages where a lambda stands for an object with one method, `convert_lambda: (lambda, wanted) => node` builds that object. The [Java guide](../languages/java.md#statements-and-expressions) has an example.

C-style rules, in which small types are widened before arithmetic, are a function:

```ling
types {
  arithmetic: usual_conversions
}

// The type that both sides are converted to
fn usual_conversions(a: Type, b: Type) -> Type? {
  if a.is_float() or b.is_float() { return widest(a, b) }
  let left  = promote(a)
  let right = promote(b)
  if left.is_signed() == right.is_signed() { return widest(left, right) }
  let (signed, unsigned) = if left.is_signed() { (left, right) } else { (right, left) }
  if unsigned.bits >= signed.bits { return unsigned }
  return signed
}

fn promote(t: Type) -> Type = if t.is_integer() and t.bits < 32 { i32 } else { t }
```

## Generics

Declare type parameters with `TypeParam`, and pass them as `type_params:`:

```ling
rule Item {
  Fn     = "fn" name:Name params:TypeParams? "(" args:Param,* ")" "->" result:Type body:Block
         => Function(name, args, body, result: result, type_params: params)
  Struct = "struct" name:Name params:TypeParams? "{" fields:FieldDecl,* "}"
         => Struct(name, fields, type_params: params)
}
rule TypeParams = "<" items:TypeParam,+ ">"
rule TypeParam  = name:Name (":" bounds:list(Type, "+", min: 1))?   => TypeParam(name, bounds: bounds)
```

```rust
fn largest<T: Ord>(items: [T]) -> T { … }
```

Type arguments are inferred at each call. Choose how generic code is compiled:

```ling
types {
  generics: specialize
}
```

| Value | What happens | Like |
|---|---|---|
| `specialize` (default) | a separate copy for each set of types; fast code, checked once | Rust |
| `templates` | a separate copy, checked again for each set of types; supports [specialisation](macros.md#templates-and-specialisation) | C++ |
| `erase` | one copy; type arguments do not exist at run time | Java, TypeScript |
| `dictionary` | one copy; interface functions are passed as hidden arguments | Haskell |
| `keep` | one copy per memory layout; type arguments can be tested at run time | C# |

More options:

```ling
types {
  variance: declared           // declared, inferred, or none
  higher_kinded: true          // type parameters that take parameters themselves: `Functor<F<_>>`
  polymorphic_values: true     // `let id = |x| x` can be used at several types
  rank: any                    // functions that take generic functions (needs an annotation)
  curry: false                 // true: calling with too few arguments gives a function
}
```

## Subtypes

```ling
types {
  subtyping: nominal
}
```

| Value | A is a subtype of B when | Like |
|---|---|---|
| `none` | never; types must be equal | Haskell |
| `nominal` | A says so (`class A extends B`) | Java, C++ |
| `structural` | A has everything B has | TypeScript, Go interfaces |

Union and intersection types are available in all modes. Nested unions are flattened, so building them two at a time is fine:

```ling
rule Type {
  Named = name:Name            => TypeName(name)

  operators {
    left "|" => (a, b) => UnionType([a, b])
    left "&" => (a, b) => IntersectionType([a, b])
  }
}
```

## Interfaces, traits and type classes

`Interface` declares what a type must provide, and `Implement` provides it. The settings make it behave like the feature you have in mind:

```ling
types {
  interfaces {
    implement: explicit        // explicit (Rust, Java, Haskell) or automatic (Go)
    overlap: forbid            // forbid, or most_specific
    orphans: forbid            // forbid implementing someone else's interface for someone else's type
    default_methods: true
    associated_types: true
    dispatch: static           // static, or dynamic, when the concrete type is unknown
    closeable: "Close"         // the interface that `With` uses to close things
  }
}
```

A type-class example in a small functional language:

```ling
rule Decl {
  Class    = "class" name:Name param:Name "where" members:aligned(Signature)
           => Interface(name, members, type_params: [TypeParam(param)])
  Instance = "instance" class:Name type:Type "where" members:aligned(Decl)
           => Implement(TypeName(class), type, members)
}
rule Signature = name:Name "::" type:Type end      => Method(name, type.params, none, result: type.result)
```

Derived implementations are ordinary helper code:

```ling
types {
  derive Show: derive_show
}

fn derive_show(type: Type) -> Node {
  let parts = type.fields.map(f => Interpolate([TextLit(f.name + ": "), Get(Self(), f.name)]))
  Implement(TypeName("Show"), type, [
    Method(name("show"), [], Call(Var("join"), [ListLit(parts), TextLit(", ")])),
  ])
}
```

## Operator overloading

By default operators only work on built-in types. Connect them to an interface or a method name:

```ling
types {
  operators {
    Add: Plus.plus             // `a + b` calls `plus` from the interface `Plus`
    Eq:  Equal.equals
    Lt:  Order.compare < 0     // `a < b` becomes `a.compare(b) < 0`
    Index: "__getitem__"       // or a plain method name, as in Python
    Call:  "operator()"
    Mul: "__mul__" or "__rmul__"   // the left side's method, then the right side's
  }
}
```

If every operator method is a prefix and the symbol, as in C++, one line is enough: `operators { method_prefix: "operator" }`.

## Empty values

```ling
types {
  empty: tracked
}
```

| Value | Meaning | Like |
|---|---|---|
| `tracked` (default) | only `option<T>` can be empty, and it must be tested before use | Rust, Kotlin, Swift, strict TypeScript |
| `everywhere` | any reference can be empty; using one throws or stops the program | Java, C# |
| `unchecked` | any pointer can be empty; using one is undefined | C, C++ |

## Narrowing

After a test, a variable has a more exact type:

```ts
if (typeof x === "string") { x.length }   // x is a string here
```

Core tests such as `TypeTest`, `IsNil`, `Eq` with a literal, and `Match` narrow automatically. To make another construct narrow, say what is true afterwards:

```ling
construct IsKind(value: Node, name: text) {
  type {
    let t = infer(value)
    when_true(value, t.only(type_called(name)))
    when_false(value, t.without(type_called(name)))
    bool
  }
  lower { Eq(Intrinsic("ling.type_name", [value], text), TextLit(name)) }
}
```

Turn this off with `narrowing: false`.

## Your own kind of type

A `typeform` adds a kind of type that Core does not have. This one adds units of measure, so that metres cannot be added to seconds:

```ling
rule Type {
  Measure = base:Type "<" unit:Name ">"           => Measure(base, map { unit: 1 })
}
rule Expr {
  Quantity = value:Decimal ~ "_" ~ unit:Name      => QuantityLit(value, unit)
}

typeform Measure(base: Type, units: map<Name, int>) {
  layout: base                                    // stored exactly like the plain number
  show {
    "{base}<{units.entries().map((u, n) => if n == 1 { u } else { "{u}^{n}" }).join("*")}>"
  }
  accepts(other) { other is Measure(b, u) and b == base and u == units }

  operator Add(a, b) { require_same(a, b); a }
  operator Sub(a, b) { require_same(a, b); a }
  operator Mul(a, b) { Measure(a.base, combine(a.units, b.units, 1)) }
  operator Div(a, b) { Measure(a.base, combine(a.units, b.units, -1)) }
}

construct QuantityLit(value: Node, unit: Name) {
  type  { Measure(f64, map { unit: 1 }) }
  lower { FloatLit(value) }
}

fn require_same(a: Type, b: Type) {
  if a.units != b.units { fail "cannot combine {a} and {b}: the units differ" }
}

fn combine(a: map<Name, int>, b: map<Name, int>, sign: int) -> map<Name, int> {
  var result = a
  for (unit, power) in b { result[unit] = (result[unit] ?? 0) + sign * power }
  return result.filter((_, power) => power != 0)
}
```

```text
Error: cannot combine Float<m> and Float<s>: the units differ
   ╭─[trip.tiny:3:7]
 3 │ print 10.0_m + 2.0_s;
   │       ───┬── ┬ ──┬──
   │          ╰───┴───╯
───╯
```

At run time there is no trace of the units, so there is no cost.

| Part of a `typeform` | Says | If left out |
|---|---|---|
| `layout: type` or `layout { … }` | how values are stored | required, unless values never exist |
| `show { … }` | how to print the type in messages | its name and arguments |
| `accepts(other) { … }` | which other types can be used where this one is expected | only an equal type |
| `reduce { … }` | turns it into a simpler type once its arguments are known | stays as it is |
| `operator Node(a, b) { … }` | the result type of a Core operator | the operator is not allowed |
| `member(name) { … }` | the type of `value.name` | the type has no members |

`reduce` is how types that calculate are made. TypeScript's `T extends U ? X : Y`:

```ling
typeform Conditional(tested: Type, against: Type, yes: Type, no: Type) {
  reduce {
    match tested {
      UnionType(options)          => UnionType(options.map(o => Conditional(o, against, yes, no)))
      _ if tested.has_unknowns()  => self
      _ if tested.is_subtype_of(against) => yes
      _                           => no
    }
  }
}
```

## Typing functions

For use in the `type` part of a [construct](meanings.md#type-checking), and in [checks](checks.md).

| Function | Does |
|---|---|
| `infer(node)` | finds the type of a node |
| `check(node, type)` | requires a type; may insert an implicit conversion |
| `require(cond, "message", at: node)` | reports the message if the condition is false |
| `same(a, b)` | requires two types to be equal, filling in unknowns |
| `unknown()` | a new type that will be worked out later |
| `resolve(type)` | the type with everything known so far filled in |
| `later(type, t => …)` | runs code once an unknown type is known |
| `set_type(name, type)` | gives a declared name its type |
| `element_type(node)` | the type of the items when looping over a node |
| `common_type(a, b)` | the smallest type that accepts both |
| `widens(a, b)` | whether `a` converts to `b` without losing anything |
| `ordered(type)` | whether `<` works on the type |
| `variant("Ok")` | the type of one enum variant, for `TypeTest` |
| `implements(type, interface)` | whether there is an implementation |
| `infer_group(declarations)` | types for declarations that use each other, made generic afterwards |
| `generalize(type)`, `instantiate(type)` | makes a type generic; makes a fresh copy of a generic type |
| `when_true(node, type)`, `when_false(node, type)` | [narrowing](#narrowing) |
| `type.is_subtype_of(other)` | subtype test |
| `type.fields`, `type.methods`, `type.params`, `type.result`, `type.bits` | parts of a type |
| `type.field(name)`, `type.own_member(name)` | one member, or `none` |
| `type.replace(a, b)` | the type with every `a` replaced by `b` |
| `type.only(t)`, `type.without(t)`, `type.without_empty()` | part of a union |
| `type_called(name)` | a type by its name |
| `widest(a, b)` | the number type that holds more |
| `check_call(call, function)` | checks the arguments of a call against one function |
| `inside_operator(Node)` | whether the value is directly inside that operator |
| `size_of(type)`, `align_of(type)`, `boxed(type)` | layout; the object form of a simple type |
| `type.is_integer()`, `is_float()`, `is_signed()`, `has_unknowns()` | tests |

**Order does not matter.** If `infer` meets a type that is not known yet, the rule waits and Ling continues with others. You never have to sort declarations by dependency. If waiting rules can no longer make progress, the programmer is asked for an annotation at the place where one helps most.

**Example: a list where every item must have the same type, with a better message**

```ling
construct UniformList(items: list<Node>) {
  type {
    let item = unknown()
    for x in items {
      let t = infer(x)
      if not attempt { same(item, t) } {
        fail "every item must have the same type" at x
          note "this item is {t}, but the first is {resolve(item)}" at items[0]
      }
    }
    ListType(item)
  }
  lower { ListLit(items) }
}
```

**Next:** [Behavior](behavior.md) · [Checks](checks.md)
