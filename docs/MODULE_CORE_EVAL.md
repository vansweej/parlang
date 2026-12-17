# Module: parlang-core eval (Arc C Core VM)

## Role

The `parlang-core` eval module implements a strict, call-by-value CEK machine
over the Arc B Core `Term` IR. It is the runtime counterpart to the Core data
model established in Arc B, and its behavior is formally specified in
[docs/CORE_OPERATIONAL_SEMANTICS.md](CORE_OPERATIONAL_SEMANTICS.md) and
justified in [docs/adr/0001-arc-c-eval-model.md](adr/0001-arc-c-eval-model.md)
and [docs/adr/0008-core-cek-machine.md](adr/0008-core-cek-machine.md).

## Public API

### `Value`

The runtime value domain, mirroring `Lit`'s base types plus function and
constructor values:

- `Int(i64)`, `Bool(bool)`, `Unit`, `Char(char)`, `Float(f64)`
- `Closure(Rc<ClosureData>)` - a non-recursive function closure. The
  shared struct `ClosureData` (crates/parlang-core/src/eval.rs) holds the
  parameter, the body and the captured environment.
- `RecClosure(Rc<RecClosureData>)` - a distinct variant whose shared
  struct `RecClosureData` also records the name the closure was bound
  under in its originating `LetRec`. The machine re-inserts that name at
  every application, so recursion can go to any depth (see "Recursion").
- `Con(name, Rc<[Value]>)` — a constructor application value; fields are shared, so clones are O(1). Build with `Value::con`.

### `Environment`

An immutable scope chain of `Rc`-shared frames mapping names to values
(crates/parlang-core/src/eval.rs). Scope-chain note: `extend` is O(1)
and shares the parent chain instead of copying it, and `lookup` walks
the chain from the innermost binding outward.

- `Environment::new()` creates an empty environment.
- `lookup` returns the innermost value bound to a name, if any.
- `extend` returns a new environment with one more binding; the receiver
  is left unchanged.

### Value sharing

Core values share structure: environments are `Rc` scope chains,
constructor payloads are `Rc<[Value]>`, and closure payloads are
`Rc<ClosureData>` / `Rc<RecClosureData>`. Variable lookup and the
recursive re-binding in `apply_rec_closure` are reference-count bumps.
The non-ignored `value_sharing_is_linear` test in
`crates/parlang/tests/value_sharing_bench.rs` guards linear peak memory.

### Term sharing

Core terms share structure too. Every child of a `Term` is an
`Rc<Term>`, constructor arguments are an `Rc<[Term]>`, and case
alternatives are an `Rc<[Alt]>` whose bodies are `Rc<Term>`. Cloning a
term therefore copies only its root node.

The machine's control holds an `Rc<Term>` and its frames hold `Rc`
handles. A step borrows the current node and keeps handles to the
children it needs. A closure shares its body with the `Lam` it came
from, so applying a closure, or unfolding a recursive one, costs O(1)
in the size of its body. Loading a program into the machine is O(1)
as well.

Pending arguments of constructors and primitives stay in their shared
argument slice. A `ConArgs` or `PrimArgs` frame keeps the slice and
the index of the next argument, so no vector is shifted. Entering one
argument, or one branch of `if`, copies only that node. Frames print
the arguments that are still pending, so trace output is unchanged.
Evaluating a long string literal (an n-deep `Cons` term) allocates
linearly. The non-ignored `core_allocation_count_is_linear` test
guards the string-literal workloads, and
`core_allocations_linear_without_literal` is its runtime-built-list
control.

Body-size tests in the bench pin the cost of a call. At
`n = 200`, a function whose body holds 128 inert padding terms
may allocate at most 1.2 times as much as one with a single
padding term. Three workload pairs are checked on both
evaluators: a saturated recursive call, a partial application
of a recursive function, and a full call of a non-recursive
curried function. Core stays near 1x on all three; it was far
above that while every call copied the body. The surface
evaluator copies a `rec` body once, when it builds the
recursive closure, and shares it on saturated calls. Partial
application, and applying a closure whose body is a `fun`,
return a peeled closure that shares the root body and counts
the `fun` layers to descend, so they copy nothing. The surface
evaluator still copies a `fun` evaluated under a `let`, `if`,
`match` or argument position, and a `rec` expression, once per
evaluation of that expression; sharing those needs a shared
AST (post-freeze).

Dropping a long constructor chain or scope chain is iterative: the
`Fields` payload and `Environment` drop through a worklist, so tearing
down a million-element runtime list never overflows the native stack.

### `EvalError`

All evaluation error variants:

- `UnboundVar` — a variable was referenced but not found in the environment.
- `NotAFunction` — application was attempted on a non-function value.
- `TypeMismatch` — an operation received operand(s) of the wrong type
  (e.g., mixed or non-numeric operands to arithmetic or `<`, or a non-`Lam` bound by
  `LetRec`).
- `DivisionByZero` — integer or float division by zero (`Float` division by `0.0` or `-0.0` mirrors the surface evaluator).
- `ArithmeticOverflow` — a checked arithmetic operation overflowed or
  underflowed.
- `NotComparable` — `eq` was applied to non-base-type operands (functions or
  constructor values).
- `NoMatchingAlt` — a `Case` scrutinee's constructor matched no alternative.
- `StepLimit` — a bounded CEK evaluation exhausted its transition fuel.

### `EvalResult`

A type alias for `Result<Value, EvalError>`.

### `eval`

```rust
pub fn eval(term: &Term, env: &Environment) -> EvalResult
```

Loads a Core `Term` and `Environment` into the CEK machine and runs it to
completion with `machine::run(term, env, None)`. It is a thin wrapper:
there is no separate big-step evaluator, and the CEK machine in
crates/parlang-core/src/machine.rs is the only Core evaluator.

### `Machine`, `run`, `trace`, `StepLimit`

`Machine` holds a steppable `State` with `Control`, an `Environment`, and a
stack of `Frame`s. `StepKind` classifies transitions as `Lookup`, `Construct`,
`Push`, `Beta`, `Unfold`, `Delta`, `Branch`, `CaseSelect`, `LetBind`, `Erase`,
or terminal `Halt`. `run` evaluates a machine to completion, while `trace`
produces `TraceStep` snapshots before each transition and a final `Halt` state.
`trace_with` streams the same sequence through `render`/`emit` callbacks
without keeping snapshots; `trace` collects through it.
Both accept optional fuel and report `EvalError::StepLimit` when it is
exhausted.

`Value` implements `Display` for raw values. `State::readback` reconstructs a
Core `Term`, so `reduction_terms` offers a textbook term view alongside the raw
machine trace. See ADR 0008 for the machine derivation and transition model.

### How eval is reached

Entry points: the `--core` file mode calls `run_core` in
crates/parlang/src/pipeline.rs. It type checks, inserts dictionaries,
elaborates and lints, then calls `eval` with an empty `Environment` and
no fuel. `parlang trace FILE --fuel N` runs `machine::run` as a preflight,
then streams `machine::trace_with` (default
fuel 10000) and reports `trace error: step limit of N exceeded` when
the fuel runs out. The Core REPL (`CoreSession`) keeps a values
`Environment` across inputs. Type-class dictionaries are ordinary `Con`
values, so `eval` needs no class support.

## Primitive encoding

Per ADR 0001 Decision 3 (Option A), primitives and branching are encoded as
reserved constructor names rather than dedicated `Term` variants, keeping the
shared `Term` AST frozen:

- `Con("if", [c, t, e])` — strict in `c` (must evaluate to `Bool`), lazy in
  the untaken branch (only the taken branch of `t`/`e` is evaluated).
- `Con("+"|"-"|"*"|"/", [a, b])` — both operands `Int` (checked
  arithmetic: `DivisionByZero` / `ArithmeticOverflow`) or both `Float`
  (IEEE 754 arithmetic; division by zero is `DivisionByZero`, as in the
  surface evaluator); `TypeMismatch` on mixed or other operands.
- `Con("<", [a, b])` — `Int`, `Char`, or `Float` operands, yields `Bool`;
  `Char` operands compare by scalar ordering, `Float` operands by IEEE
  ordering (NaN compares `false`).
- `Con("eq", [a, b])` — restricted to base values (`Int`, `Bool`, `Unit`,
  `Char`, `Float`); `Float` operands are compared via `f64::to_bits`
  bit-equality, `Char` operands by scalar equality; function or constructor
  operands are rejected with `NotComparable`. Strings are `List Char`, not a
  primitive value; the retired primitive-string helpers are recorded in
  ADR 0004.

The `eq` float semantics are intended, not accidental: under bit-equality,
`NaN == NaN` is **true**, and `0.0 != -0.0` (signed zero is distinct from its
negation).

Slice 6e update: `eq` on mismatched base operands (for example `Int` versus
`Bool`) now yields `TypeMismatch` rather than `false`. Such terms cannot arise
in lint-clean Core, so the stricter rule is observable only on hand-built
ill-typed terms.

### Show primitives

The machine also dispatches the reserved names `$show_len`, `$show_at`,
and `$show_string` (`eval_con` and `prim_arity` in
machine.rs). `$show_len` takes one argument and the
other primitives two (`if` is dispatched separately and takes three).
`apply_show` computes them with crates/parlang-core/src/show_text.rs:

- `$show_len v` is the length of the show text of an `Int`, `Float` or
  `Char` value, and `$show_at v i` is its i-th character. `Int` text is
  decimal with any minus sign. `Float` text is the Rust Debug form
  (such as `1.0`, `1e20`, `NaN`, `inf`). `Char` text is a quoted literal
  such as `'a'`, with escapes.
- `$show_string q xs` (`apply_show_string`) shows a whole string in one
  delta step: it walks the `List Char` `xs` in a loop and returns the
  quoted text, each char escaped as above, as a list built with the
  constructor names of the one-char string `q`.
- Errors: a bad subject or argument shape gives `TypeMismatch`. A
  negative or out-of-range index gives `TypeMismatch`, displayed as
  `type mismatch: expected index below N, found I`. A length overflow
  gives `ArithmeticOverflow`.

## Recursion

`LetRec` evaluation builds a self-binding recursive closure:
`Term::LetRec(n, ty, v, b)` (name, annotated type, value, body)
requires `v` to be a `Term::Lam`, wraps it as a `Value::RecClosure` capturing
the environment at definition time (without pre-inserting `n`), and binds `n`
to that closure before evaluating `b`. Crucially, the recursive name is
**re-bound at every application** — not just once at definition — which is
what allows recursion of arbitrary depth to terminate correctly rather than
unwinding exactly one level and raising `UnboundVar`. See ADR 0001 Decision 4
for the full rationale.

## List demonstration

Lists are ordinary data. The implicit surface prelude declares
`data List a = Nil | Cons a (List a)`. It is linked into each program
that uses it and elaborated to Core data, so list values are plain
`Value::Con` values. The golden test crates/parlang-driver/tests/golden.rs
runs `core_list.par` with `--core`.

## References

- [docs/CORE_OPERATIONAL_SEMANTICS.md](CORE_OPERATIONAL_SEMANTICS.md)
- [docs/adr/0001-arc-c-eval-model.md](adr/0001-arc-c-eval-model.md)
- [docs/adr/0008-core-cek-machine.md](adr/0008-core-cek-machine.md)
- Benjamin C. Pierce, *Types and Programming Languages* (TAPL), Ch. 5, 6, 7.
- Olivier Danvy, "A Rational Deconstruction of Landin's SECD Machine",
  BRICS-RS-03-13.
