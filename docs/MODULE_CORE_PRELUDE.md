# Core Prelude Module (crates/parlang-core/src/prelude.rs)

This guide covers the Core-level prelude in `parlang-core`. It is a small
seed environment, not the standard library that ParLang programs use.

## Role

`prelude.rs` builds a tiny seed environment that binds only `not`. It builds
the term with the Core builder (`lam`, `con`, `var`, `bool_`) and evaluates
it into an `Environment` (see `prelude.rs`, lines 50-62).

The module is re-exported from `crates/parlang-core/src/lib.rs` as `prelude`
and `PreludeError`, but only tests call it: the in-file tests
`prelude_builds`, `not_true_is_false` and `from_build_error_converts`,
`crates/parlang-core/tests/core_prelude.rs`, and
`crates/parlang/tests/examples_execution_tests.rs`.

The product pipeline does not use the seed environment: `run_core` in
`pipeline.rs` evaluates each elaborated program in an empty `Environment`.

## Public API

- `pub fn prelude() -> Result<Environment, PreludeError>` returns the seed
  environment, or the first build or evaluation error.
- `PreludeError` has two variants: `Build(BuildError)` and `Eval(EvalError)`.
  It implements `Display`, `std::error::Error`, and `From` for both wrapped
  error types, so `?` works inside the builder code.

## Where the Real Prelude Comes From

The standard prelude is the surface module `crates/parlang/std/prelude.par`,
which every program imports implicitly. The module loader links only the
prelude declarations that a program reaches. The linked program then goes
through type checking, `insert_dictionaries`, `elaborate_program`, lint
(`check_elaborated`) and Core evaluation, so prelude functions run on Core
as ordinary elaborated code.

The surface prelude provides `data List a` (deriving `Eq`, `Ord`),
`data Option a` (deriving `Eq`, `Ord`, `Show`), the classes `Functor`,
`Applicative` and `Monad` with instances for `Option` and `List`, the
functions `append`, `foldr`, `foldl`, `length`, `reverse`, `filter`,
`concat`, `head`, `tail` (both return `Option`) and `fromOption`, and the
operators `>>=`, `<$>` and `<*>`. See [PRELUDE.md](PRELUDE.md) for the full
reference and [MODULE_MODULES.md](MODULE_MODULES.md) for how linking works.

## Strings

Strings are `List Char`, using the `List` type from the surface prelude
(ADR 0004). Show text for base values is built with the reserved primitives
`$show_len`, `$show_at`, `$show_str_len` and `$show_str_at`, and a whole
string is shown by `$show_string`; see
[MODULE_CORE_EVAL.md](MODULE_CORE_EVAL.md).

## Lint

`prelude_env()` in `lint.rs` registers only `List` and is meant for tests.
The product lints each elaborated program against the data environment that
the elaborator produces.

## See Also

- [MODULE_CORE_EVAL.md](MODULE_CORE_EVAL.md)
- [MODULE_CORE_LINT.md](MODULE_CORE_LINT.md)
- [CORE_OPERATIONAL_SEMANTICS.md](CORE_OPERATIONAL_SEMANTICS.md)
- [MODULE_ELABORATE.md](MODULE_ELABORATE.md)
- [PRELUDE.md](PRELUDE.md)
- [MODULE_MODULES.md](MODULE_MODULES.md)
- [ADR 0001: Arc C eval model](adr/0001-arc-c-eval-model.md)
- [ADR 0004: Core Char and strings](adr/0004-core-char-and-strings.md)
