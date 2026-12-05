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
