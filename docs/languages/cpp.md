# Guide: C++

> This guide shows how the language fits the design. It is ahead of the implementation; see [how far this version gets](../status.md#what-that-means-for-the-language-guides).

C++ is the largest language in these guides. Ling removes much of the work (parsing, overloading, templates, exceptions and class layout are settings or short definitions), but the language has a very large number of rules. Expect a pleasant dialect in weeks, and full C++ in years.

The definition builds on [C](c.md):

```ling
language Cpp extends "../c/c.ling" {
  files: "*.cpp", "*.cc", "*.hpp"
  command: "cppl"
}

option std: "17" | "20" | "23" = "20"     "the language version"

names {
  overloads: by_type
  argument_lookup: true
  namespaces: shared
  parent_order: depth_first
}
types {
  generics: templates
  subtyping: nominal
  operators { method_prefix: "operator" }
}
behavior {
  memory: manual { destructors: scope }
  errors: exceptions { cost: zero_when_unused }
  objects: fixed { abi: itanium }
}
use std.cpp.names
```

`operators { method_prefix: "operator" }` means that `a + b` looks for a function called `operator+`, as a member or on its own.

## Classes

```ling
extend rule Item {
  Class = key:("class" | "struct") name:Name final:"final"? (":" bases:Base,+)? "{" members:Member* "}" ";"
        => Class(name, with_access(members, if key == "class" { "private" } else { "public" }),
                 parents: bases, final: final)
}

rule Base = access:Access? virtual:"virtual"? type:Type      => Parent(type, access, virtual)

rule Member {
  Access  = word:Access ":"
  Field   = static:"static"? type:TypeSpec items:InitDeclarator,+ ";"
  Method  = virtual:"virtual"? static:"static"? type:TypeSpec target:Declarator const:"const"?
            override:"override"? end:(Body | "=" "0" ";" | ";")
  Init    = name:Name "(" params:ParamDecl,* ")" (":" inits:MemberInit,+)? body:Body
  Destroy = virtual:"virtual"? "~" name:Name "(" ")" body:Body   => Destructor(body)
  Friend  = "friend" item:Item
}
rule Access = word:("public" | "protected" | "private")          => word
```

`public:` applies to everything after it, which a small helper takes care of:

```ling
fn with_access(members: list<Member>, start: text) -> list<Node> {
  var access = start
  var result = []
  for m in members {
    match m {
      Member.Access => access = m.word
      Member.Field  => for i in m.items { result.push(make_field(m, i, access)) }
      Member.Method => result.push(make_method(m, access))
      Member.Init   => result.push(Constructor(m.params, m.body, initializers: m.inits, visibility: access))
      _             => result.push(m)
    }
  }
  result
}
```

`Parent` is a construct of this definition that records the kind of inheritance. Method tables, casts between parents, and virtual inheritance follow from `abi: itanium`, so objects can be exchanged with code compiled by GCC or Clang on Linux and macOS.

## Templates

```ling
extend rule Item {
  Template = "template" "<" params:TemplateParam,* ">" constraint:Requires? item:Item
           => item.with(type_params: params, where: constraint)
}
rule TemplateParam {
  Type  = ("typename" | "class") pack:"..."? name:Name? ("=" default:Type)?  => TypeParam(name, default: default, pack: pack)
  Value = type:Type pack:"..."? name:Name? ("=" default:Expr)?               => ConstParam(name, type, default: default, pack: pack)
}
```

`generics: templates` provides:

- checking in two phases: names that do not depend on the parameters when the template is declared, everything else when it is used
- choosing between specialisations
- failed substitutions that remove a candidate, instead of being an error (SFINAE)
- `if constexpr` with [`StaticIf`](../reference/macros.md#compile-time-evaluation)
- merging identical copies from different files

Concepts are conditions on the parameters:

```ling
extend rule Item {
  Concept = "concept" name:Name "=" cond:Expr ";"            => Const(name, StaticEval(cond))
}
extend rule Expr {
  Requires = "requires" "(" params:ParamDecl,* ")" "{" tests:RequireTest* "}"   => RequiresExpr(params, tests)
}
rule RequireTest = value:Expr ("->" type:Type)? ";"

construct RequiresExpr(params: list<Node>, tests: list<Node>) {
  scope { inside { for p in params { declare p.name }; visit tests } }
  type  { bool }
  lower {
    let ok = tests.all(t => attempt {
      let found = infer(t.value)
      if t.type is some(wanted) { check(t.value, wanted) }
    } is some(_))
    BoolLit(ok)
  }
}
```

## The awkward ambiguities

**`a < b > c`** is a template argument list if `a` names a template, and two comparisons otherwise:

```ling
extend rule Expr {
  Special = name:Name "<" args:TemplateArg,* ">" when names_template(name)   => Var(name, type_args: args)
}
fn names_template(name: Name) -> bool = not (lookup(name)?.type_params ?? []).is_empty()
```

**`T x();`** looks like a variable, but declares a function (the "most vexing parse"). The standard says that anything that can be a declaration is one:

```ling
extend rule Stmt {
  prefer Declare = item:Declaration
}
```

It is also a good place for a warning:

```ling
check vexing_parse(d: Stmt.Declare) {
  if enclosing(Function) is some(_) and d.item is Extern(name, [], ...) {
    warn "this declares a function, not a variable" at d
      help "write `{name}\{\}` to create a variable"
  }
}
```

**Dependent names.** Inside a template, `T::x * y` is a multiplication unless `typename` comes first. `names_type` answers `false` for names that depend on a template parameter, which is what the standard asks for.

**`>>`** needs nothing: the lexer only finds `>>` where an operator can be.

## Lambdas, `auto`, ranges

```ling
extend rule Expr {
  Lambda = "[" capture:Capture,* "]" ("(" params:ParamDecl,* ")")? mutable:"mutable"? ("->" result:Type)? body:Body
         => Lambda(params, body, result: result, capture: capture)
}
rule Capture {
  AllValue = "="       => by_value
  AllRef   = "&"       => by_reference
  Value    = name:Name
  Ref      = "&" name:Name
}
extend rule Type {
  Auto     = "auto"                                          => InferType()
}
extend rule Stmt {
  ForRange = "for" "(" type:TypeSpec ref:("&" | "&&")? name:Name ":" source:Expr ")" body:Stmt
           => ForEach(name, source, body)
}
```

A lambda without captures that is used as a function pointer is converted automatically.

## References and moving

`T&` and `T&&` are `RefType` with an extra mark. Overload resolution uses it to prefer `T&&` for temporary values:

```ling
typeform RvalueRef(item: Type) {
  layout: ptr<item>
  show { "{item}&&" }
  accepts(other) { other == item and other.is_temporary() }
}
```

`std::move` is then ordinary library code: a cast to `RvalueRef`. Leaving out copies of returned values is done by Core.

## What is left

| Not covered | Comment |
|---|---|
| the standard library | needs nearly all of C++ and many compiler built-ins before libc++ or libstdc++ will compile |
| modules (`import std;`) | syntax is easy; file formats differ between compilers |
| coroutines | `Await` and `Yield` do the hard part; `promise_type` has to be connected |
| MSVC compatibility | `abi: msvc` covers layout and names, not language extensions |
| detailed rules | initialization alone has more than ten forms |

A realistic goal is a C++-like language that can call existing C++ libraries: this definition, with the rules you dislike removed. `remove Stmt.Goto` is one line.

**See also:** [Macros and templates](../reference/macros.md#templates-and-specialisation) · [Overloading](../reference/names.md#overloading)
