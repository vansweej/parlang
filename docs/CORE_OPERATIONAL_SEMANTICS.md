# Core Operational Semantics (Arc C)

> This document assumes ADR [0001-arc-c-eval-model](adr/0001-arc-c-eval-model.md)
> Decision 3 Option A: primitives and branching are encoded as reserved
> constructor names dispatched by the VM, not as dedicated `Term` variants.

## Overview

The rules below give the reference **big-step, call-by-value,
environment-based** operational semantics for the Arc B Core `Term` IR.
The executable evaluator is the small-step CEK machine in
`crates/parlang-core/src/machine.rs`: `parlang_core::eval::eval` simply
calls `machine::run` with no fuel limit, and the machine implements these
big-step rules (see "CEK machine transitions" below for the mapping).
This follows TAPL Ch. 5 (call-by-value operational
semantics), Ch. 6 (nameless/De Bruijn representation), Ch. 7 (an ML
implementation of the evaluator), and BRICS-RS-03-13 (Danvy, "A Rational
Deconstruction of Landin's SECD Machine").

## Values

The value domain is:

```
v ::= n                         -- integer
    | b                         -- boolean
    | ()                        -- unit
    | c                         -- char (Unicode scalar value)
    | f                         -- float
    | <closure ρ, x, t>         -- function closure
    | <recclosure ρ, g, x, t>   -- recursive function closure
    | C(v₁..vₙ)                 -- constructor application
```

This maps to the Rust `Value` enum:

- `Int(i64)`
- `Bool(bool)`
- `Unit`
- `Char(char)`
- `Float(f64)`
- `Closure(Box<ClosureData>)`: a function closure; the boxed struct
  holds the parameter, the body and the captured environment.
- `RecClosure(Box<RecClosureData>)`: a distinct variant from `Closure`
  whose boxed struct also carries the recursive binding's name.
- `Con(name, Vec<Value>)`

## Environments

ρ is a finite map from names to values. Environments are persistent:
an environment is an `Rc`-shared scope chain (`head: Option<Rc<Scope>>`).
Extending it pushes one new scope that points at the shared parent, an O(1)
operation that leaves the original unchanged:
`extend(&self, name, value) -> Environment`. Lookup walks the chain from
the newest scope outward.

## Evaluation rules

The big-step judgement `ρ ⊢ t ⇓ v` is defined by cases on `Term`:

### `Var`

Lookup the name in ρ. An unbound name is an error (`UnboundVar`).

### `Lit`

Injects the literal into the corresponding value (`Int`, `Bool`, `Unit`,
`Char`, `Float`).

### `Lam(x, τ, t)`

```
ρ ⊢ Lam(x, τ, t) ⇓ <closure ρ, x, t>
```

The type annotation τ is ignored at runtime.

### `App(t₁, t₂)`

Strict in both positions:

```
ρ ⊢ t₁ ⇓ callee
ρ ⊢ t₂ ⇓ v_arg
```

- If `callee` is `<closure cenv, x, body>`: evaluate `body` under
  `cenv[x ↦ v_arg]`.
- If `callee` is `<recclosure cenv, g, x, body>`: evaluate `body` under
  `cenv[g ↦ callee][x ↦ v_arg]` — the rec-name `g` is re-bound at EACH
  application.
- Otherwise: `NotAFunction`.

### `Let(x, t₁, t₂)`

Strict:

```
ρ ⊢ t₁ ⇓ v₁
ρ[x ↦ v₁] ⊢ t₂ ⇓ v
─────────────────────
ρ ⊢ Let(x, t₁, t₂) ⇓ v
```

### `LetRec(x, ty, t₁, t₂)`

`t₁` is expected to be a `Lam`; it becomes a `RecClosure` capturing the
current environment ρ **without** pre-inserting the name `x` into it. `t₂` is
then evaluated under `ρ[x ↦ recclosure]`.

The `LetRec` type annotation `ty` (the binder's declared type, checked by
Core Lint) is erased at evaluation time and plays no role in the rule above.

### `Case(t, alts)`

Strict in the scrutinee. `t` must reduce to a constructor value
`Con(C, [v..])`. The alternative whose constructor name equals `C` is
selected; its positional binders are bound to `[v..]` (the binder count must
equal the field count) and its body is evaluated under that extended
environment. If no alternative matches, evaluation fails with
`NoMatchingAlt(C)`. A non-constructor scrutinee or a binder/field count
mismatch fails with `TypeMismatch`. There is no default alternative: `Case`
tables produced by elaboration cover the complete constructor family (Wadler
1987, ch. 5).

### `TyLam` and `TyApp`

Type abstractions and type applications are erased at run time. Evaluating
a `TyLam` or `TyApp` yields the same value as its body or function term.
The CEK machine steps through them with an `Erase` transition (trace label
`erase`) and does not change the value.

### `Con` reserved-name rules (Option A)

- **`Con("if", [c, thn, els])`**: `c ⇓ Bool(b)`; if `b` is `true`, evaluate
  `thn`; otherwise evaluate `els`. The other branch is **not** evaluated.
- **`Con("+"/"-"/"*"/"/" , [a, b])`**: both `a` and `b` evaluate to `Int`,
  or both to `Float`. For `Int`, apply checked arithmetic: division by zero
  yields `DivisionByZero`, and a `None` result from a checked operation
  (overflow/underflow) yields `ArithmeticOverflow`. For `Float`, apply plain
  IEEE 754 arithmetic (results may be infinite or NaN), except that division
  by `0.0` or `-0.0` yields `DivisionByZero`, mirroring the surface
  evaluator. Mixed or other operands yield `TypeMismatch`.
- **`Con("<", [a, b])`**: `Int`, `Char`, or `Float` operands (both the same),
  result is `Bool`; `Float` uses IEEE ordering, so a NaN operand gives `false`.
  `Char` operands compare by scalar (code-point) ordering. Mixed or other
  operand types yield `TypeMismatch`.
- **`Con("eq", [a, b])`**: base-type operands only. `Float` operands are
  compared via `f64::to_bits` bit-equality; `Char` operands by scalar
  equality. `Closure`/`RecClosure`/`Con` operands yield `NotComparable`.
- A generic `Con(name, args)` with a non-reserved `name` evaluates all `args`
  strictly, left-to-right, and yields `Con(name, [v..])`.

### Reserved primitives and show primitives

The reserved primitives are `if`, `+`, `-`, `*`, `/`, `<`, `eq`,
`$show_len`, `$show_at`, `$show_str_len`, `$show_str_at`, and
`$show_string`. Each
primitive is a `Con` node with a reserved name, must be fully applied, and
takes no type arguments. `if` has arity 3, `$show_len` and `$show_str_len`
have arity 1, and all others have arity 2.

The show primitives let generated `Show` code build a `List Char` from a
primitive value:

- `$show_len v => n`: `n : Int` is the length of the show text of an
  `Int`, `Float`, or `Char` value `v`. An `Int` shows as its decimal
  digits, including a minus sign. A `Float` shows in Rust Debug form, such
  as `1.0`, `1e20`, `NaN`, or `inf`. A `Char` shows as a quoted literal
  such as `'a'`, with escapes for newline, tab, carriage return,
  backslash, and single quote.
- `$show_at v i => c`: `c : Char` is the character at index `i` of that
  show text.
- `$show_str_len c => n` and `$show_str_at c i => d` do the same for the
  text of `Char` `c` as it appears inside a shown string. That text escapes
  double quote, backslash, newline, tab, and carriage return, but leaves a
  single quote raw.
- `$show_string q xs => s`: `q` is the one-character string `"\""` and
  `xs : List Char`. `s` is the shown string of `xs`: a double quote, each
  character escaped as for `$show_str_len`, then a double quote. It is
  built with the constructor names of `q` and takes one step.

An index that is negative or out of range fails with `TypeMismatch`,
displayed as `type mismatch: expected index below N, found I`. A length
overflow fails with `ArithmeticOverflow`.

## Errors

`EvalError` variants:

- `UnboundVar`
- `NotAFunction`
- `TypeMismatch`
- `DivisionByZero`
- `ArithmeticOverflow`
- `NotComparable`
- `NoMatchingAlt`
- `StepLimit` (displayed `step limit exceeded`): the fuel budget ran out

## Note on branching laziness

General `Con` arguments are evaluated strictly, left-to-right. The reserved
`if` primitive is a special case: it is lazy in its two branches — only the
taken branch is evaluated.

## Note on `eq` float semantics

`eq` on `Float` uses `f64::to_bits` bit-equality. This is **intended**, not a
bug: under bit-equality, `NaN == NaN` is **true**, and `0.0 != -0.0` (signed
zero is distinct from its negation). Strings are `List Char`, not a primitive
value; the retired primitive-string helpers are recorded in ADR 0004.

Slice 6e update: mismatched base operands to `eq` reduce to a `TypeMismatch`
error rather than `false`, consistent with explicitly-typed, lint-clean Core.

## CEK machine transitions

The executable evaluator realizes the rules above as a CEK machine with state
`<control, rho, k>`, where `control` is `Eval(term)` or `Return(value)`, `rho`
is an environment, and `k` is a stack of `Frame`s. The frames are `AppArg`,
`AppCall`, `LetBody`, `IfBranch`, `PrimArgs`, `ConArgs`, and `CaseAlts`.

The representative transitions are:

| State | Transition |
| --- | --- |
| `<Eval(x), rho, k>` | `-> <Return(rho(x)), rho, k>` (`Lookup`) |
| `<Eval(literal or lambda), rho, k>` | `-> <Return(value), rho, k>` (`Construct`) |
| `<Eval(f a), rho, k>` | `-> <Eval(f), rho, AppArg(a, rho) : k>` (`Push`) |
| `<Return(callee), rho, AppArg(a, rho0) : k>` | `-> <Eval(a), rho0, AppCall(callee) : k>` (`Push`) |
| `<Return(closure), rho, AppCall(argument) : k>` | `-> <Eval(body), rho1, k>` (`Beta` or `Unfold`) |
| `<Return(value), rho, LetBody(x, body, rho0) : k>` | `-> <Eval(body), rho0[x = value], k>` (`LetBind`) |
| `<Return(bool), rho, IfBranch(t, e, rho0) : k>` | `-> <Eval(t or e), rho0, k>` (`Branch`) |
| `<Return(value), rho, PrimArgs(...) : k>` | `-> <Return(result), rho, k>` (`Delta`) |
| `<Return(constructor), rho, CaseAlts(...) : k>` | `-> <Eval(body), rho1, k>` (`CaseSelect`) |

The machine also performs `Erase` for type abstractions and applications and
records `Halt` only after returning a final value with an empty continuation.

### Fuel

`machine::run(term, env, fuel)` and the tracing entry point take
`fuel: Option<usize>`. `None` means unbounded. `Some(n)` allows at most `n`
transitions; when the budget runs out, the run returns `Err(StepLimit)`.
`parlang trace FILE --fuel N` (default 10000) reports
`trace error: step limit of N exceeded` when the budget runs out. Its final
`result:` line comes from a separate untraced run that uses no fuel. The
`--core` file mode also runs with no fuel limit.

## References

- Benjamin C. Pierce, *Types and Programming Languages* (TAPL), Ch. 5, 6, 7.
- Olivier Danvy, "A Rational Deconstruction of Landin's SECD Machine",
  BRICS-RS-03-13.
