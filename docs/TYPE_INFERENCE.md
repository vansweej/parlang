# Type Inference

ParLang infers the type of every expression in a program. You do not
need to write type annotations: the type checker works out the most
general type that each expression can have. This guide explains how it
does that.

## Overview

ParLang uses Hindley-Milner type inference with Algorithm W, the
standard algorithm for ML-family languages. Type checking is mandatory.
It runs on every program after the parser and module linker, and before
the program runs. This is true in the REPL, in file mode and with
`--core`. A program that does not type check never runs.

Type checking also does two more checks. It checks every `match`
statically for exhaustiveness, and it checks that the type of the
program result can be shown with `Show`.

The result of inference is a principal type: every other valid type for
the expression is an instance of it. The rest of this guide shows
inferred types like `forall t0. t0 -> t0`. Read `forall t0.` as "for
any type t0".

## Seeing Inferred Types

The surface REPL prints the type of each body before its value:

```text
> let id = fun x -> x in (id 1, id true)
Type: (Int, Bool)
(1, true)
```

There is no `:type` command. To see the types of declarations in a
file, dump the typed stage:

```text
parlang prog.par --dump --stage typed
```

This prints a `Program : <type>` line and one line per top-level
declaration, followed by the typed body tree. For example:

```text
  decl 0: Let id : forall t0. t0 -> t0
```

Type variables print as `t0`, `t1`, and so on. The numbers are not
renumbered, so the names you see may differ from the ones in this
guide. A program whose result is a function is rejected because
functions cannot be printed. Use the typed dump to see function types.

## Core Concepts

### Type Variables

A type variable stands for a type that is not known yet. When the
checker meets a new variable, such as a lambda parameter, it gives it a
fresh type variable. Later constraints may fix that variable to a
concrete type, or it may stay general.

```parlang
fun x -> x
-- inferred type (not output): forall t0. t0 -> t0
```

### Substitutions

A substitution is a mapping from type variables to types, written here
as `t0 := Int`. Applying a substitution replaces each variable by its
type. Inference builds up one substitution as it goes, and applies it
to every type it produces.

### Unification

Unification makes two types equal by finding a substitution. Unifying
`t0 -> Bool` with `Int -> t1` gives `t0 := Int` and `t1 := Bool`. When
no substitution exists, as for `Int` and `Bool`, the program is
rejected with a `Cannot unify types` error.

```parlang
fun x -> x + 1
-- inferred type (not output): Int -> Int
```

### Let-Polymorphism

A `let` binding is generalised. Type variables that do not appear in
the surrounding environment become quantified, so each use of the name
can pick a different type. A lambda parameter is not generalised.

```parlang
let id = fun x -> x in (id 1, id true)
-- id : forall t0. t0 -> t0  (inferred type, not output)
```

If you pass `id` as a lambda parameter instead, `id 1` and `id true`
would need one parameter type to be both `Int` and `Bool`, and the
program would be rejected.

## Algorithm W Step by Step

Each derivation below lists the facts the checker records, in order.

A variable. With `id : forall t0. t0 -> t0` in scope:

```text
id            look up the scheme forall t0. t0 -> t0
              instantiate with a fresh t5
result        t5 -> t5
```

A lambda, `fun x -> x + 1`:

```text
x             fresh t0
x + 1         left operand t0, right operand Int
              unify t0 with Int        t0 := Int
              result of + is Int
result        Int -> Int
```

An application, `(fun x -> x + 1) 41`:

```text
function      Int -> Int               (as above)
argument      41 : Int
result        fresh t1
              unify Int -> Int with Int -> t1
              Int = Int, t1 := Int
result        Int
```

A let with generalisation, `let id = fun x -> x in (id 1, id true)`:

```text
fun x -> x    x : t0, type t0 -> t0
generalise    t0 is not free in the environment
              id : forall t0. t0 -> t0
id 1          instantiate t1 -> t1, unify with Int -> t2
              t1 := Int, t2 := Int
id true       instantiate t3 -> t3, unify with Bool -> t4
              t3 := Bool, t4 := Bool
result        (Int, Bool)
```

An if expression, `fun b -> if b then 1 else 2`:

```text
b             fresh t0
condition     unify t0 with Bool       t0 := Bool
branches      then 1 : Int, else 2 : Int
              unify Int with Int
result        Bool -> Int
```

The two branches of an `if` must have the same type. The condition must
be `Bool`.

## Type Schemes

A type scheme is a type with some variables quantified, such as
`forall t0. t0 -> t0`. Names bound by `let` (local or top-level) have
schemes. Lambda parameters and `rec` names have plain types.

### Generalisation

After the checker infers the right-hand side of a `let`, it
generalises the type. It quantifies every variable that is free in the
type but not free in the environment. ParLang has no value
restriction, so any `let` right-hand side is generalised. In the
implementation this is `TypeEnv::generalize` (and
`generalize_constrained` when class constraints are involved).

### Instantiation

Each use of a name with a scheme replaces the quantified variables
with fresh type variables (`TypeEnv::instantiate`). This is why two
uses of `id` can have different types.

## Unification Rules

The unifier (`unify`) handles these cases:

- Equal base types (`Int`, `Bool`, `Char`, `Float`, `()`) unify.
- A type variable unifies with any type by binding it, after the occurs
  check below. A variable unifies with itself without a binding.
- Function types unify their argument and result types in turn.
- Applied types such as `Option t0` unify when the type names match
  and the arguments unify pairwise.
- Tuples unify when they have the same arity, component by component.
- Records unify only when they have exactly the same field names. The
  field types then unify pairwise. Records are closed.
- An applied type variable, such as `f a` in a higher-kinded class,
  unifies with an applied type such as `List Int` by binding `f` to the
  type constructor.

Two record types with different field names fail with
`Record types have different fields`. Any other pair fails with
`Cannot unify types: A and B`.

### Occurs Check

A variable cannot be bound to a type that contains it, because the
result would be infinite. Self-application is the classic example:

```parlang
fun x -> x x
```

This is rejected with a message of the shape
`Occurs check failed: t0 occurs in t0 -> t1`. The variable numbers
may differ.

## Data Types

Each constructor of a `data` declaration gets a scheme. With the
prelude `Option`, the constructor `Some` has the scheme
`forall t0. t0 -> Option t0`, and `None` has `forall t0. Option t0`.
Using a constructor instantiates its scheme, just like a variable.
A `match` arm on a constructor pattern instantiates the scheme too, and
unifies the result with the scrutinee type.

A constructor pattern with the wrong number of arguments is an error:
`Constructor 'Some' expects 1 arguments, but got 2`.

## Type Classes and Constraints

Some operators create wanted constraints. `==` and `!=` require `Eq`.
`<`, `<=`, `>` and `>=` require `Ord`. Class methods add the
constraints of their class. The checker solves each constraint against
the known instances: built-in, derived, prelude and user instances.

When a `let` is generalised, constraints on quantified variables are
kept in the scheme:

```parlang
let same = fun a -> fun b -> a == b in same 1 2
-- same : forall t0. Eq t0 => t0 -> t0 -> Bool  (inferred, not output)
```

A constraint with no instance fails with, for example,
`no instance for Ord Bool`. A constraint on a variable that is neither
quantified nor fixed by the rest of the program is reported as an
`ambiguous type variable in constraint` error.

The program result must have a `Show` instance. If the result type
still contains unresolved variables, they default to `()` for printing.
So a body of `Nil` prints `[]`.

## Arithmetic and Defaulting

The operators `+`, `-`, `*` and `/` need two operands of the same type,
either `Int` or `Float`. Nothing is converted automatically. Mixing
them fails with `Cannot unify types`. If neither operand type is known,
the operator defaults to `Int`:

```parlang
fun a -> fun b -> a + b
-- inferred type (not output): Int -> Int -> Int
```

The operator `(+)` used as a value also has type `Int -> Int -> Int`.
For `Float` arithmetic, give one operand a known `Float` type, or use a
section such as `(+ 1.5)`.

Annotating the whole binding does not help: the body is inferred
first, `a + b` defaults to `Int`, and the binding is then rejected
because `Int` does not unify with the `Float` annotation. Annotating a
parameter does help, because its type is known before the body is
checked: `fun (a : Float) -> fun b -> a + b` has type
`Float -> Float -> Float`.

## Pattern Matching

The scrutinee of a `match` is inferred first. Each pattern is then
typed against it. Variables in a pattern are bound to the matching
component types. Literal patterns (`Int`, `Char`, `Bool`) unify the
literal type with the scrutinee, and there are no `Float` patterns. All
arm bodies must have one type. After inference, the match is checked
for exhaustiveness. See
[EXHAUSTIVENESS_CHECKING.md](EXHAUSTIVENESS_CHECKING.md).

## Error Messages

- `Cannot unify types: Int and Bool` - two types must be equal but are
  not, as in `if 1 then 2 else 3`. The order of the two types may vary.
- `Occurs check failed: t0 occurs in t0 -> t1` - an infinite type, as
  in `fun x -> x x`. The variable numbers may differ.
- `Unbound variable: x` - an unknown name in the REPL. In file mode,
  the module linker reports first that the name is not in scope.
- `Constructor 'Some' expects 1 arguments, but got 2` - a constructor
  pattern with the wrong arity.
- `no instance for Show (t0 -> t0)` - a missing instance, here a
  function used as the program result.
- `ambiguous type variable in constraint ...` - a constraint that
  nothing determines.
- `Expected record type, got t0` - a field access on a value whose
  record type is not known yet, as in `fun p -> p.age`.
- `Field 'f' not found. Available fields: [...]` - a field access on a
  record without that field.
- `Non-exhaustive match: missing false` - a `match` that does not cover
  every value.

In file mode these are prefixed with `type error:`. In the REPL they
are prefixed with `Type error:`.

## Limitations

- `rec` is monomorphic: the recursive name has one type inside its own
  body, so polymorphic recursion is not possible.
- A bare lambda parameter cannot be used as a record, because field
  access needs a known record type and annotations have no record
  form. Passing it through a function with a known record type first
  works; see [RECORDS.md](RECORDS.md).
- Annotations have no record, tuple or unit types.
- Arithmetic on unknown operands defaults to `Int`.
- Type aliases take no parameters.

## Implementation Map

- `crates/parlang/src/types.rs` - `Type`, `TypeVar`, `TypeScheme`
- `crates/parlang/src/typechecker.rs` - `TypeEnv` (`instantiate`,
  `generalize`, `generalize_constrained`), `unify`, `infer`,
  `infer_binop`, `infer_match`, `infer_rec`, `typecheck`,
  `typecheck_program`
- `crates/parlang/src/typed_ast.rs` - `typed_program_to_text`
- `crates/parlang/src/match_coverage.rs` - `check_match`
- `crates/parlang/src/derive.rs` - `validate_deriving`,
  `derive_instances`
- `crates/parlang/src/parser.rs` - `type_annotation`
- Tests in `crates/parlang/tests/`: `type_inference_tests.rs`,
  `type_annotation_tests.rs`, `typechecker_advanced_tests.rs`,
  `type_alias_tests.rs`, `generic_types_tests.rs`,
  `sum_type_tests.rs`, `top_level_decl_tests.rs`,
  `examples_execution_tests.rs`

## See Also

- [TYPE_SYSTEM.md](TYPE_SYSTEM.md) - the types of ParLang
- [TYPE_ANNOTATIONS.md](TYPE_ANNOTATIONS.md) - optional annotations
- [EXHAUSTIVENESS_CHECKING.md](EXHAUSTIVENESS_CHECKING.md) - match checks
- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md) - the normative reference
- [MODULE_TYPECHECKER.md](MODULE_TYPECHECKER.md) - checker internals

Further reading:

- Hindley, R. (1969). The principal type-scheme of an object in
  combinatory logic.
- Milner, R. (1978). A Theory of Type Polymorphism in Programming.
- Damas, L. and Milner, R. (1982). Principal type-schemes for
  functional programs.
- Pierce, B. C. (2002). Types and Programming Languages.
