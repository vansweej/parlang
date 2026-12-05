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
`Expected record type, got t0`. Annotations have no record form, so a
lambda parameter can never be used as a record. A missing field
reports the available fields. See [RECORDS.md](RECORDS.md).

## Data Types and the Prelude

A `data` declaration introduces a new type with constructors. It can
be top-level, ending in `;`, or local, written as `data ... in e`. Data
types can be polymorphic and recursive:

```parlang
data Tree a = Leaf | Node (Tree a) a (Tree a) deriving (Show);
Node Leaf 1 Leaf
-- prints: Node Leaf 1 Leaf
```

Constructor applications are curried, like `Some 3` or `Cons 1 Nil`.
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

## See Also

- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md) - the normative reference
- [TYPE_INFERENCE.md](TYPE_INFERENCE.md) - how inference works
- [TYPE_ANNOTATIONS.md](TYPE_ANNOTATIONS.md) - writing type annotations
- [EXHAUSTIVENESS_CHECKING.md](EXHAUSTIVENESS_CHECKING.md) - match coverage
- [PRELUDE.md](PRELUDE.md) - the implicit prelude
- [ADR 0019](adr/0019-built-in-ord-show-and-deriving.md) - Ord, Show and
  deriving
