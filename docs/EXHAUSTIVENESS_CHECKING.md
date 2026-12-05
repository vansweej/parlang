# Exhaustiveness Checking

## Overview

ParLang checks every `match` expression for exhaustiveness during type
checking. `infer_match` calls `check_match` in
`crates/parlang/src/match_coverage.rs`. The check is sound: a match it accepts
always has an arm for every value of the scrutinee's type. A non-exhaustive
match is rejected with `TypeError::NonExhaustiveMatch { missing }`, and the
program is not evaluated. No runtime warning is ever printed.

## How coverage is decided

Coverage is decided per type:

- `Bool`: both `true` and `false` must be covered.
- `Unit`: `()` covers the type.
- Tuples and records each have a single constructor. Their components are
  checked position by position. A partial record pattern covers the fields it
  omits.
- Data types are covered by their declared constructors, each with its
  payload covered.
- `Int` and `Char` literals never complete a match. Add a variable or `_`
  arm. There are no `Float` patterns.
- Nested patterns are checked position by position, so `Some (Some n)` plus
  `None` still misses `Some None`.

## Witnesses

`missing` lists example patterns that no arm matches, for instance `_`,
`true`, `()`, `Some None`, `Cons _ _`, `Some (Some _)`, `(Nil, Cons _ _)` and
`{x: _, y: _}`.

## Examples

Rejected:

```parlang
let f = fun o -> match o with
| Some (Some n) -> n
| None -> 0
in f None
```

Error: `Non-exhaustive match: missing Some None`

Accepted:

```parlang
let f = fun o -> match o with
| Some (Some n) -> n
| Some None -> 1
| None -> 0
in f None
```

## Unknown constructors

Every constructor in a pattern or expression must be in scope. It can be
declared by a `data` declaration in the program, imported, or provided by
the implicit prelude (`Nil`, `Cons`, `None`, `Some`). `LT`, `EQ` and `GT`
are built in. Otherwise the program is rejected before it runs: in file
mode the module linker reports that the name is not in scope, and the
type checker reports `UnknownConstructor`.

## Runtime

`EvalError::PatternMatchNonExhaustive` can only occur when code is evaluated
without type checking, through the library `eval` API.

The Core pipeline has its own backstops. The Core lint rejects a
non-exhaustive case with `LintError::NonExhaustiveCase`, and the Core
evaluator reports an error when no case alternative matches. A
well-typed program cannot reach either one.

The checker does not report redundant or unreachable arms. An arm that
can never match is accepted.

## See also

- [Sum Types](SUM_TYPES.md)
- [Typechecker Module](MODULE_TYPECHECKER.md)
