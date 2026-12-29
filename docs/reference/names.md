# Names reference

> This page describes the whole design. [What works today](../status.md) lists the parts that are not built yet.

Ling connects each use of a name to its declaration. The Core nodes that declare something (`Let`, `Function`, `Param`, `Class`, `Import` and others) already know their scopes, so most languages need nothing from this page.

The `names` block changes the rules:

```ling
names {
  variables: after
  functions: anywhere
  shadowing: allow
  unused: warn
}
```

## All settings

| Setting | Values (default first) | Meaning |
|---|---|---|
| `variables` | `after`, `anywhere` | whether a variable can be used above its declaration |
| `functions` | `anywhere`, `after` | the same for functions and types |
| `scope` | `block`, `function` | how far a variable is visible |
| `assignment` | `update`, `declare` | whether `x = 1` can create a new variable |
| `shadowing` | `allow`, `warn`, `forbid`, `forbid_same_scope` | whether an inner name can hide an outer one |
| `redeclare` | `forbid`, `allow` | whether a name can be declared twice in one scope |
| `unknown` | `error`, `runtime` | what happens with a name that is not declared |
| `namespaces` | `shared`, `split` | whether types and values can have the same name |
| `overloads` | `forbid`, `by_count`, `by_type` | whether functions can share a name |
| `argument_lookup` | `false`, `true` | C++: also search the namespaces of the argument types |
| `unused` | `off`, `warn`, `error` | unused variables, imports and private functions |
| `ignore_unused` | `"_"` | names starting with this are never reported as unused |
| `case` | `sensitive`, `insensitive` | whether `Total` and `total` are the same name |

Every setting can also be given for one kind of name: `shadowing(parameters): forbid`.

## Settings for well-known languages

**C**

```ling
names {
  variables: after
  functions: after
  namespaces: split
  shadowing: allow
}
```

**Python**

```ling
names {
  scope: function
  assignment: declare
  unknown: runtime
}
```

With `assignment: declare`, a name that is assigned anywhere in a function is local to that whole function, unless `Global` or `Outer` says otherwise. Using it too early is the familiar error:

```text
Error: `count` is used before it has a value
   ╭─[main.snake:3:11]
 3 │     print(count)
   │           ──┬──
   │             ╰── used here
 4 │     count = 1
   │     ──┬──
   │       ╰── this makes `count` a local variable of `f`
───╯
  help: write `global count` to use the variable outside the function
```

**JavaScript** has both kinds of variable, so each declaration chooses:

```ling
rule Stmt {
  Var   = "var" name:Name ("=" value:Expr)? ";"     => Let(name, value, scope: function)
  Let   = "let" name:Name ("=" value:Expr)? ";"     => Let(name, value, scope: block)
  Const = "const" name:Name "=" value:Expr ";"      => Const(name, value)
}
```

`scope:` is accepted by every node that declares a name, and overrides the setting for that one declaration. Its values are `block`, `function`, `module` and `program`.

**Java**

```ling
names {
  overloads: by_type
  shadowing: forbid
  shadowing(fields): allow
}
```

## Separate worlds for names

With `namespaces: split`, a type and a value can have the same name. The grammar decides which is meant: `TypeName(name)` looks up a type and `Var(name)` looks up a value.

```ling
names {
  namespaces: split
}
```

You can add more. C has a separate one for `struct` tags, and another for labels:

```ling
names {
  namespaces: values, tags, labels
}

rule Type {
  Tagged = "struct" name:Name     => TypeName(name, in: tags)
  Plain  = name:Name              => TypeName(name)
}
rule Item {
  Struct = "struct" name:Name "{" fields:FieldDecl* "}" ";"   => Struct(name, fields, in: tags)
}
```

## Overloading

`by_count` allows functions with the same name and a different number of parameters. `by_type` chooses by argument types.

```ling
names {
  overloads: by_type
}
```

The best candidate is found as follows:

1. Collect the functions with that name that accept the number of arguments.
2. Drop those whose parameter types do not accept the arguments.
3. Give each argument a cost: `0` for an exact match, `1` for a widening conversion, `2` for a conversion to a parent type, `3` for a user-defined conversion.
4. A candidate wins if it is at least as good for every argument and better for at least one.
5. If there is no single winner, the error lists the candidates and explains why each was not chosen.

Change the costs with a function that gives a number, or `none` if the conversion is not allowed:

```ling
names {
  overloads: by_type
  rank: java_rank
}

fn java_rank(from: Type, to: Type) -> int? {
  if from == to { return 0 }
  if widens(from, to) { return 1 }
  if from.is_subtype_of(to) { return 2 }
  if boxed(from) == to { return 10 }       // int to Integer: only if nothing else fits
  return none
}
```

For complete control, replace the whole decision:

```ling
names {
  overloads: by_type
  choose: pick_overload
}

fn pick_overload(call: Node, options: list<Function>) -> Function {
  let fitting = options.filter(f => attempt { check_call(call, f) } is some(_))
  if fitting.length == 1 { return fitting[0] }
  let special = fitting.filter(f => f.type_params.is_empty())
  if special.length == 1 { return special[0] }      // prefer the one without type parameters
  fail "this call fits {fitting.length} functions" at call
}
```

`attempt` is described in [helper code](helpers.md#attempt).

## Members

`Get(object, name)` searches the object's type, then its parents, then extensions that are in scope. For something else, give a `members` function:

```ling
names {
  members: find_member
}

// Look in the type itself, then in everything it embeds (as in Go)
fn find_member(owner: Type, name: Name) -> Member? {
  if owner.own_member(name) is some(m) { return m }
  let found = owner.fields.filter(f => f.attribute("embedded"))
                          .keep(f => find_member(f.type, name))
  if found.length > 1 { fail "`{name}` is in more than one embedded type" at name }
  return found.first()
}
```

For languages with multiple inheritance:

```ling
names {
  parent_order: c3             // depth_first (default), c3 (Python), or a function
}
```

## Visibility

Declarations take a `visibility:` part. Define what the words mean:

```ling
names {
  visibility {
    default:   module
    public:    everywhere
    protected: class_and_children
    private:   class
    internal:  package
  }
}

rule Modifier = word:("public" | "protected" | "private" | "internal")   => word
```

The allowed areas are `everywhere`, `package`, `module`, `file`, `class`, `class_and_children` and `function`. Using something out of reach is an error that shows the declaration.

## Looking names up in helper code

| Function | Gives |
|---|---|
| `lookup(name)` | the declaration, or `none` |
| `lookup(name, in: types)` | the same, in another namespace |
| `name.declaration` | the declaration of a name that is already connected |
| `declaration.uses` | every place that uses it |
| `scope_of(node)` | the scope around a node |
| `scope.names` | every name visible there |
| `similar(name)` | visible names with a similar spelling, best first |

```ling
construct Defined(name: Name) {
  type  { bool }
  lower { BoolLit(lookup(name) is some(_)) }
}
```

**Next:** [Types](types.md)
