# ADR 0019: Built-in Ord, Show and Deriving

## Status

Accepted (TM-8a, TM-8b1, TM-8b2a, TM-8b2b, TM-8b3, TM-8b4, TM-8c,
TM-8c2, TM-8d).

Builds on `docs/adr/0013-type-classes.md`,
`docs/adr/0014-dictionary-passing.md`,
`docs/adr/0016-superclasses.md` and
`docs/adr/0018-typed-modules-and-prelude.md`.

## Context

The comparison operators were primitives that defaulted to `Int`.
Results were printed by two printers that did not agree. The surface
`Display` printed `Cons` chains and `<function x>`, and Core used a
temporary type-directed renderer. There was no `deriving`, so users
wrote `Eq` instances by hand.

## Decision

- `Ord` is a built-in class with superclass `Eq` and the method
  `compare : a -> a -> Ordering`. `data Ordering = LT | EQ | GT` is
  built in. `< <= > >=` add an `Ord` constraint and do not default.
  The prelude has no `max` or `min`.
- `Show` is a built-in class with the method `show : a -> String`.
  `String` is the program's string type: the type that owns the
  `Cons` and `Nil` constructors used by string literals, applied to
  `Char`. The linker and the REPL session record these constructors
  by name (the `StringNames` seam).
- Every `Show` dictionary has a hidden `$showList` field, following
  Haskell's `showList`. `Char` overrides it so that a list of
  characters shows as a string literal.
- Show text is built from hidden primitives (`$show_len`,
  `$show_at`, `$show_str_len`, `$show_str_at`) in
  `parlang_core::show_text`. Source programs cannot name them.
- Built-in instances: `Eq` for `Int Bool Char Float Ordering ()`,
  `Ord` for `Int Char Float Ordering ()` and `Show` for
  `Int Float Char Bool Ordering ()`. `Show (List a)` holds for the
  string list. Tuples and non-empty records get structural `Eq`,
  `Ord` and `Show`. Dictionary insertion generates these dictionaries
  as typed declarations.
- `deriving (Eq, Ord, Show)` on a top-level `data` declaration
  generates instance declarations inside the type checker
  (`derive.rs`). Derived code calls the hidden method aliases `$show`
  and `$compare`. Derived `show` is Haskell style: a field's text is
  parenthesised when it starts with `-`, or when it starts with an
  uppercase letter and contains a space.
- Output: file mode and both REPLs print the `show` text of the
  result, and the surface evaluator and `--core` print the same bytes.
  For output only, result type variables constrained only by
  `Show`/`Eq`/`Ord` default to `()`. A function result is a type
  error. The temporary renderer (`render.rs`) is deleted.

## Alternatives rejected

- Keeping the renderer: there would still be two sources of truth.
- A built-in `List` or `String` type: users keep their own lists, and
  the prelude's list is an ordinary data type.
- Output based on `Display`: it cannot respect user instances.
- Deriving as surface declarations: generating instances in the
  checker keeps parsing and the module system unchanged.
- A hidden `showsPrec`-style precedence field: the text rule is
  simpler.
- `Ord Bool`: `true < false` stays the error
  `no instance for Ord Bool`.

## Consequences

- `==` and `compare` work on tuples, records, `()` and derived types.
  Values print the same way on every evaluator.
- Known limits:
  - A user class cannot redeclare `Show` (`DuplicateClass`) or
    declare a method named `show` (`DuplicateMethod`). A value
    binding named `show` shadows the method in user code, as for
    any method (`docs/adr/0013-type-classes.md`).
  - The parenthesisation rule can fire wrongly for hand-written show
    text that starts with an uppercase letter and contains a space.
  - Derived `show` costs O(depth x size).
  - `{}` has no instances, and `Bool` has no `Ord`.
  - Higher-kinded result variables are not defaulted, so a bare
    `pure 1` result is ambiguous.
  - Instances are checked in source order.

Later changes: LB-6 (2026-12) added the hidden primitive `$show_string`.
The `Char` instance's `$showList` now calls it, so showing a `String` is
linear on both evaluators instead of a generated recursive walk.
BL-2 (2026-12) removed the then-unused primitives `$show_str_len` and
`$show_str_at`; only `$show_len`, `$show_at` and `$show_string` remain.

## References

- `crates/parlang/src/typechecker.rs`
- `crates/parlang/src/derive.rs`
- `crates/parlang/src/dictionary/show.rs`
- `crates/parlang/src/dictionary/structural.rs`
- `crates/parlang/src/output.rs`
- `crates/parlang-core/src/show_text.rs`
- `crates/parlang/examples/deriving.par`
- `docs/adr/0018-typed-modules-and-prelude.md`
