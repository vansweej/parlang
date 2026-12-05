# Type System

ParLang is statically typed. Every program is type checked with
Hindley-Milner inference before it runs, so most programs need no type
annotations at all. This guide is a tour of the types you work with
and how the checker treats them.

## Overview

Running a program goes through four stages: parsing, module linking
(imports plus the implicit prelude), type checking, and evaluation.
Type checking is mandatory in both file mode and the REPL. It uses
Algorithm W, checks every match for exhaustiveness, and checks that
the program result can be shown. A program that fails any of these
checks is never evaluated.

A well-typed program cannot apply a non-function, add a number to a
boolean, access a missing record field, or fall off the end of a
match. Runtime errors remain possible for integer overflow, division
by zero and very deep recursion.

The normative rules live in section 4 of
[LANGUAGE_SPEC.md](LANGUAGE_SPEC.md); the inference algorithm is
explained in [TYPE_INFERENCE.md](TYPE_INFERENCE.md).

## Base Types

### Int

Signed 64-bit integers such as `0`, `42` and `-7`. Arithmetic uses
`+ - * /` and is checked: overflow is a runtime error and a literal
that does not fit is a parse error. Division by zero is a runtime
error.

```parlang
1 + 2 * 3
-- prints: 7
```

### Float

Floating-point numbers written as digits, a dot and digits, such as
`2.5` or `-0.5`; there is no exponent form. Both operands of an
arithmetic operator must have the same type, so `1 + 2.5` is a type
error.

```parlang
2.5 + 1.0
-- prints: 3.5
```

### Bool

The values `true` and `false`, produced by comparisons and consumed by
`if`. Bool supports `==` and `!=` but has no ordering.

```parlang
if 3 < 4 then true else false
-- prints: true
```

### Char

Single characters in single quotes, such as `'a'`. The escapes `\n`,
`\t`, `\r`, `\\`, `\'` and `\"` are supported. A Char result prints
with its quotes.

```parlang
'a'
-- prints: 'a'
```

### Unit

`()` is both the unit type and its only value. It marks "no
interesting result".

```parlang
()
-- prints: ()
```

### Ordering

A built-in data type with the constructors `LT`, `EQ` and `GT`. It is
the result type of `compare` and supports Eq, Ord and Show. You cannot
declare your own `Ordering`; that is a duplicate type name error.

```parlang
let cmp = fun a -> fun b -> if a < b then LT else GT;
cmp 1 2
-- prints: LT
```

## Strings

ParLang has no separate string type and no `String` type name. A string
literal is a `List Char` built from the prelude constructors: `"ab"`
is `Cons 'a' (Cons 'b' Nil)`. Types print as `List Char`, and a string
result prints quoted.

Because strings are lists, the prelude list functions work on them:
`length`, `append`, `reverse`, `filter`, `map`, `foldr`, `foldl`,
`concat`, `head` and `tail`.

```parlang
reverse "abc"
-- prints: "cba"
```

The example library `crates/parlang/examples/string.par` provides more
helpers such as `strlen`, `strcat` and `streq`. A program in the same
directory imports them with `import "string.par";`. See
[STRINGS.md](STRINGS.md).

## Function Types

A function from `A` to `B` has type `A -> B`. Functions are curried: a
two-argument function takes one argument and returns another function.
The arrow associates to the right, so `Int -> Int -> Int` means
`Int -> (Int -> Int)`.

Functions are values and can be passed to other functions:

```parlang
let twice = fun f -> fun x -> f (f x);
twice (fun n -> n + 1) 5
-- prints: 7
```

Functions have no Show instance, so a program whose result is a
function is rejected by the type checker with a message like
`type error: no instance for Show (t0 -> t0)`. The variable names may
differ.

## Tuples and Records

A tuple groups a fixed number of values of possibly different types:
`(1, true)` has type `(Int, Bool)`.

A record groups named fields: `{x: 1, y: false}` has type
`{x: Int, y: Bool}`. Record types are closed and exact: a record has
exactly the listed fields. Records print with their fields sorted by
name.

```parlang
let p = {y: false, x: 1};
p
-- prints: {x: 1, y: false}
```

Field access `e.x` and record patterns need the record type to be
known already, for example from a let-bound record literal or from a
function that returns a record. Applied to an unresolved type, such as
a lambda parameter in `fun p -> p.age`, they fail with
`Expected record type, got t0`. Annotations have no record form. To
use a parameter as a record, pass it through a function whose type is
a known record type and read the fields of the result, as in
`(asPoint p).x`; [RECORDS.md](RECORDS.md) explains this pattern. A
missing field reports the available fields.

## Data Types and the Prelude

A `data` declaration introduces a new type with constructors. It can
be top-level, ending in `;`, or local, written as `data ... in e`. Data
types can be polymorphic and recursive:

```parlang
data Tree a = Leaf | Node (Tree a) a (Tree a) deriving (Show);
Node Leaf 1 Leaf
-- prints: Node Leaf 1 Leaf
```

A constructor is always applied to all its arguments, like `Some 3` or
`Cons 1 Nil`; a bare `Some` or a partial `Cons 1` is rejected.
Applying a constructor to the wrong number of arguments is a type error
such as `Constructor 'Some' expects 1 arguments, but got 2`.

The implicit prelude provides `List` (`Nil`, `Cons`) and `Option`
(`None`, `Some`). Declarations in your own program take precedence
over prelude names. See [PRELUDE.md](PRELUDE.md).

A program result must have a Show instance. A top-level data type gets
one from a `deriving` clause:

```parlang
data Shape = Circle Int | Square Int deriving (Show);
Circle 3
-- prints: Circle 3
```

Only `Eq`, `Ord` and `Show` can be derived, and only on top-level data
types. A result of a local data type cannot be shown. See
[ADR 0019](adr/0019-built-in-ord-show-and-deriving.md).

## Type Aliases

A type alias gives a name to an existing type: top-level
`type Name = Int;` or local `type F = Int -> Int in e`. The right-hand
side may use only `Int`, `Bool`, arrows, parentheses and other alias
names. Aliases take no parameters and are transparent: an alias and the
type it names are interchangeable.

```parlang
type Num = Int;
let n : Num = 3;
n + 1
-- prints: 4
```

## Type Inference

The checker uses Algorithm W. Every `let` and top-level `let` is
generalised, so one definition can be used at several types:

```parlang
let id = fun x -> x;
(id 1, id true)
-- prints: (1, true)
```

Recursive functions use `rec`. A `rec` binding is monomorphic inside
its own body:

```parlang
let fact = rec f -> fun n -> if n == 0 then 1 else n * f (n - 1);
fact 5
-- prints: 120
```

A composition helper `fun f -> fun g -> fun x -> f (g x)` gets a fully
polymorphic type built from three type variables, without any
annotation. See [TYPE_INFERENCE.md](TYPE_INFERENCE.md).

## Type Annotations

Annotations are optional. They can appear in the forms
`let x : T = e;`, `fun (x : T) -> e` (parentheses required), and in
class method signatures. Lowercase type variables in an annotation are
flexible: the checker may specialise them. There is no annotation
syntax for tuples, records or unit, and no constraints (`=>`). See
[TYPE_ANNOTATIONS.md](TYPE_ANNOTATIONS.md).

## Type Classes

Type classes describe operations that only some types support. A
function that uses a class method gets a constraint on its type.
Classes are implemented by dictionary passing.

### Eq, Ord and Show

Three classes are built in:

- `Eq` provides `==` and `!=`.
- `Ord` provides `<`, `<=`, `>`, `>=` and `compare`. `compare`
  returns a value of the built-in type `Ordering` (`LT`, `EQ` or
  `GT`). `Ord` requires `Eq`.
- `Show` provides `show`, which turns a value into a string (a
  `List Char`).

`Int`, `Char`, `Float`, `Ordering` and `()` have `Eq` and `Ord`
instances. `Bool` has `Eq` but no `Ord`, so `true < false` fails with
`no instance for Ord Bool`. `Show` covers `Int`, `Float`, `Char`,
`Bool`, `Ordering`, `()` and `List a` when `a` has `Show`.

Tuples (two or more components) and non-empty records get structural
instances when every component has one. Tuples compare from left to
right. Records compare field by field in field-name order. Functions
and the empty record `{}` have no instances. Strings compare
lexicographically. Float equality is exact.

```parlang
compare 1 2
-- prints: LT
```

```parlang
(1, 'a') < (1, 'b')
-- prints: true
```

```parlang
show 42
-- prints: "42"
```

### Deriving

A top-level `data` declaration can derive `Eq`, `Ord` and `Show`.
Write `deriving` and the class names after the constructors. For a
single class you can leave out the parentheses: `deriving Ord`. Local
`data ... in e` declarations cannot derive. `Ord` requires `Eq`,
derived or written by hand. A rejected clause reports
`cannot derive C for T: reason`.

```parlang
data Color = Red | Green | Blue deriving (Eq, Ord, Show);
(Red < Blue, show Green)
-- prints: (true, "Green")
```

Constructors are ordered as they are declared. For the design, see
[ADR 0019](adr/0019-built-in-ord-show-and-deriving.md).

### User-Defined Classes

A class declares method signatures over one type parameter. An
instance supplies the method bodies for one type. Both declarations are
top-level and end with `;`:

```parlang
class Size a where { size : a -> Int };
instance Size Bool where { size = fun b -> if b then 1 else 0 };
size true + size false
-- prints: 1
```

To give a class a superclass, add a context before its name, for
example `class Eq a => Ord2 a where { lte : a -> a -> Bool };`.
An instance can have a context too: `instance Ctx => Name T where`.
Do not redeclare `Eq`, `Ord` or `Show`. Doing so reports an error such
as `Duplicate class: Eq`.

### Constructor Classes

A class parameter can stand for a type constructor such as `Option` or
`List`. In method signatures, apply it to a type, as in `f a`. Kinds are
inferred. A mismatch reports `Kind mismatch for T: expected kind k,
found k`. The prelude defines `Functor` (`map`), `Applicative`
(`pure`, `ap`) and `Monad` (`bind`), with instances for `Option` and
`List`.

```parlang
map (fun x -> x + 1) (Some 3)
-- prints: Some 4
```

The prelude also defines the operators `>>=`, `<$>` and `<*>`.
For do-notation, see [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md).

### Constraints in Types

You never write constraints. Inference collects them, and
generalisation keeps the ones on quantified variables. For example,
`let same = fun x -> fun y -> x == y;` has this scheme:

```text
forall t0. Eq t0 => t0 -> t0 -> Bool
```

A constraint on a variable that is neither generalised nor fixed to
a concrete type is reported as `ambiguous type variable in
constraint ...`.

## Exhaustiveness

Every `match` is checked during type checking. A missing case is a
type error that names an example of an unmatched value (a witness),
such as `type error: Non-exhaustive match: missing false`. Other
witnesses look like `Some None`, `Cons _ _` or `{x: _, y: _}`.

A match on `Int` or `Char` literals also needs a variable or `_` arm.
There are no Float patterns. Redundant arms are not reported. See
[EXHAUSTIVENESS_CHECKING.md](EXHAUSTIVENESS_CHECKING.md).

## Program Output

The value of the program body is printed with `show`, so the type of
the body needs a `Show` instance. A body that is a function, or a value
of a type without `Show` (for example a local data type), is a type
error such as `no instance for Show T`. A result type that is still
unknown defaults to `()` for printing. For example, `Nil` prints `[]`.

Some printed forms:

```text
42
2.5
'a'
"hi"
[1, 2, 3]
(1, true)
{a: 1, b: true}
Some 3
()
```

## Type Errors

Errors start with a prefix that names the stage. In file mode the
prefixes are `Parse error:`, `module error:`, `type error:` and
`Error:` (runtime). The REPL uses `Type error:`, `Evaluation error:`
and `Module error:`. Common type errors:

- `Cannot unify types: ...` - two types must be equal but are not
  (mixed Int/Float arithmetic, an annotation mismatch).
- `Unbound variable: x` - a name is not defined. In file mode, the
  module linker reports that the name is not in scope instead.
- `Occurs check failed: ...` - a type would have to contain itself.
- `Expected record type, got t0` - field access on a value whose
  record type is not known yet.
- `Field 'f' not found. Available fields: [...]` - wrong field name.
- `Constructor 'C' expects N arguments, but got M` - arity mismatch.
- `no instance for C T` - a missing class instance.
- `Non-exhaustive match: missing ...` - a missing match case.
- `Duplicate type name: T`, `Duplicate constructor: C`,
  `Duplicate class: C`, `Duplicate instance: ...` - a name or instance
  is declared twice.

## Using the Type Checker

In the REPL, a showable result is printed after a `Type:` line:

```text
> 1 + 2
Type: Int
3
```

To see the schemes of top-level lets, run
`parlang FILE --dump --stage typed`. It prints `Program : <ty>` and
then one line per declaration, such as
`decl 0: Let id : forall t0. t0 -> t0`. Type variable numbers can
differ. From Rust, call `parlang::typecheck` for an expression or
`typecheck_program` for a program. See
[MODULE_TYPECHECKER.md](MODULE_TYPECHECKER.md).

## Guarantees and Limitations

Well-typed programs never get stuck on a type mismatch. Some runtime
errors are still possible: division by zero, integer overflow, and
`recursion limit exceeded` for deep recursion that is not in tail
position.

Limitations:

- Annotations have no tuple, record or unit forms.
- A bare lambda parameter cannot be used as a record (`p.x`).
- `rec` is monomorphic.
- Arithmetic on operands of unknown type defaults to `Int`.
- Type aliases take no parameters.
- `deriving` works only on top-level `data`.
- Redundant match arms are not reported.

## See Also

- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md) - the normative reference
- [TYPE_INFERENCE.md](TYPE_INFERENCE.md) - how inference works
- [TYPE_ANNOTATIONS.md](TYPE_ANNOTATIONS.md) - writing type annotations
- [EXHAUSTIVENESS_CHECKING.md](EXHAUSTIVENESS_CHECKING.md) - match coverage
- [PRELUDE.md](PRELUDE.md) - the implicit prelude
- [ADR 0019](adr/0019-built-in-ord-show-and-deriving.md) - Ord, Show and
  deriving
