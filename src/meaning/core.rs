//! The table of Core nodes: their parts, and whether this version can compile them.
use std::collections::HashMap;
use std::sync::OnceLock;

pub struct Part { pub name: &'static str, pub optional: bool }
pub struct Sig { pub parts: Vec<Part>, pub ready: bool }

/// One node per line. `?` marks optional parts. A line that starts with `~` is part of the
/// design but cannot be compiled yet; using it is reported instead of being ignored.
const TABLE: &str = "
IntLit value type?
FloatLit value type?
TextLit value
CharLit value
BoolLit value
Unit
Interpolate parts
ListLit items
~ArrayLit items
TupleLit items
~SetLit items
MapLit entries
Entry key value
Spread value
Index object index
Slice object from? to? step?
Length object
Append object value
Contains object value
Range from to inclusive? step?
Var name type_args?
Let name value? type? mutable? hoist? per_iteration?
Const name value type?
LetPattern pattern value
Assign target value
Update target op value result?
Global name
Outer name
Add left right overflow?
Sub left right overflow?
Mul left right overflow?
Div left right
FloorDiv left right
Rem left right
Mod left right
Pow left right
Neg value
Eq left right
Ne left right
Lt left right
Le left right
Gt left right
Ge left right
Same left right
And left right
Or left right
Not value
BitAnd left right
BitOr left right
BitXor left right
BitNot value
Shl left right
Shr left right
UShr left right
Concat left right
Block items result?
Seq items
If cond then otherwise?
While cond body step? label? otherwise?
DoWhile body cond label?
Loop body label?
ForEach name source body label? otherwise? async?
Break value? label?
Continue label?
Switch value cases fallthrough?
Case values body
Default body
~Goto name
~Label name
Nothing
Match value arms exhaustive?
Arm pattern body guard?
~NextArm
AnyPattern
BindPattern name inner? type? mutable?
ValuePattern value
RangePattern from? to? inclusive?
TuplePattern parts
ListPattern parts
RestPattern name?
RecordPattern type? fields open?
FieldPattern name pattern?
VariantPattern name parts
~TypePattern type name?
OrPattern options
~RefPattern inner mutable?
Function name params body result? type_params? where? throws? async? generator? const? inline? visibility? linkage? attributes?
Lambda params body result? capture? this? async? generator?
Param name type? default? rest? keyword_only? by?
Call callee args type_args?
NamedArg name value
Return value?
Extern name params result? library? variadic?
Struct name fields type_params? packed? align? derive? attributes?
~Union name fields
Enum name variants type_params? base? derive?
Variant name fields? value?
Class name members parents? interfaces? type_params? abstract? final? derive?
Interface name members parents? type_params?
Implement interface type members type_params? where?
Extend type members type_params?
Field name type? default? static? mutable? visibility? bits?
Method name params body? result? static? virtual? override? abstract? final? throws? visibility? receiver? type_params? async? generator?
Constructor params body name? initializers? throws? visibility?
~Destructor body
~Property name type? get? set?
New type args
RecordLit type? fields base?
FieldInit name value
ObjectLit fields prototype?
Get object name
Delete target
Self
Super
Nil
Some value
IsNil value
Unwrap value message?
Coalesce value fallback
GetSafe object name
~CallSafe callee args
Throw value? cause?
Try body catches finally? otherwise?
Catch body name? type? guard?
Propagate value
Defer body
~With value body name?
Panic message
Assert cond message?
~Await value
~Yield value?
~YieldFrom source
~Spawn body
~Join handle
~ChannelNew type? size?
~Send channel value
~Receive channel
~Select arms default?
~SelectArm operation body name?
~Lock object body
~Atomic op target value? order?
AddressOf value
Deref pointer
~Borrow value mutable?
~Move value
~Copy value
Alloc type count?
Free pointer
~Drop value
~Unsafe body
PointerAdd pointer count
TypeName name
AppliedType base args
ListType item
ArrayType item size
MapType key value
~SetType item
TupleType items
~RecordType fields open?
FunctionType params result async?
OptionType inner
PointerType item const?
~RefType item mutable? lifetime?
~UnionType options
~IntersectionType parts
~LiteralType value
TypeParam name bounds? default? variance? kind? pack?
~ConstParam name type default? pack?
~LifetimeParam name bounds?
~ForAllType params body
~QualifiedType constraints body
DynType interfaces
~ImplType interfaces
~MemberType type name
InferType
AnyType
NeverType
UnitType
SelfType
TypeAlias name type type_params? open?
~TypeSignature name type
~NewType name type type_params? derive?
Cast value type
~CastUnchecked value type
~CastTry value type
TypeTest value type bind?
~TypeOf value
SizeOf type
Annotate value type
~Module name items
Import path names? alias? all? static?
ImportName name alias?
Export item
~Include path
~MacroRules name arms
~MacroArm pattern template
~MacroCall name tokens
StaticEval value
StaticIf cond then otherwise?
StaticAssert cond message?
~Specialize target args members
Attribute name args?
Intrinsic name args type
~InlineAsm template outputs? inputs? clobbers?
LlvmIR text args type
~Thunk value
~Force value
~TailCall callee args
Unreachable
Likely cond expected?
Print value newline?
ReadLine
";

/// Parts that are part of the design but change nothing in this version. `ling` warns about them.
pub fn no_effect(kind: &str, part: &str) -> bool {
    matches!(part, "visibility" | "derive" | "throws" | "where" | "virtual" | "override" | "receiver" | "capture" | "packed" | "align" | "cause" | "keyword_only" | "by" | "hoist" | "bits" | "open" | "variance" | "pack" | "initializers" | "const")
        || matches!((kind, part), ("Lambda", "this") | ("Enum", "base") | ("Variant", "value") | ("Constructor", "name"))
}

pub fn signature(kind: &str) -> Option<&'static Sig> {
    static T: OnceLock<HashMap<&'static str, Sig>> = OnceLock::new();
    T.get_or_init(|| TABLE.lines().filter(|l| !l.is_empty()).map(|l| {
        let ready = !l.starts_with('~');
        let mut w = l.trim_start_matches('~').split(' ');
        let name = w.next().unwrap();
        (name, Sig { ready, parts: w.map(|p| Part { name: p.trim_end_matches('?'), optional: p.ends_with('?') }).collect() })
    }).collect()).get(kind)
}
pub fn names() -> Vec<&'static str> { TABLE.lines().filter(|l| !l.is_empty()).map(|l| l.trim_start_matches('~').split(' ').next().unwrap()).collect() }

pub const BINARY: &[&str] = &["Add", "Sub", "Mul", "Div", "FloorDiv", "Rem", "Mod", "Pow", "Eq", "Ne", "Lt", "Le", "Gt", "Ge", "Same", "BitAnd", "BitOr", "BitXor", "Shl", "Shr", "UShr", "Concat"];
pub const COMMUTES: &[&str] = &["Add", "Mul", "And", "Or", "Eq", "BitAnd", "BitOr", "BitXor"];

/// The usual meaning of an operator symbol.
pub fn default_op(symbol: &str, fix: crate::definition::ast::Fix) -> Option<&'static str> {
    use crate::definition::ast::Fix::{Postfix, Prefix};
    if fix == Prefix { return Some(match symbol { "-" => "Neg", "!" | "not" => "Not", "~" => "BitNot", "+" => "Plus", _ => return None }) }
    if fix == Postfix { return None }
    Some(match symbol {
        "+" => "Add", "-" => "Sub", "*" => "Mul", "/" => "Div", "%" => "Rem", "**" => "Pow",
        "==" => "Eq", "!=" => "Ne", "<" => "Lt", "<=" => "Le", ">" => "Gt", ">=" => "Ge",
        "&&" | "and" => "And", "||" | "or" => "Or", "&" => "BitAnd", "|" => "BitOr", "^" => "BitXor",
        "<<" => "Shl", ">>" => "Shr", ">>>" => "UShr", "=" => "Assign", ".." => "Range",
        s if s.len() > 1 && s.ends_with('=') && !matches!(s, "==" | "!=" | "<=" | ">=") => return default_op(&s[..s.len() - 1], fix).filter(|o| BINARY.contains(o)).map(|_| "Update"),
        _ => return None,
    })
}
