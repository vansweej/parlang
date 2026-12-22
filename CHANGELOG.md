# Changelog

All notable changes to ParLang are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.5.0] - 2026-12-22

This release ends the version freeze. It is the first release since 0.2.0,
which was an untyped interpreter.

### What's available in 0.5.0

- A strict, ML-like functional language: Int, Float, Bool, Char, Unit, strings
  as `List Char`, tuples, closed records, `let`, `fun`, `rec` with tail calls,
  `if` and `match`.
- Mandatory Hindley-Milner type inference, with optional type annotations and
  type aliases (`type`). Ill-typed programs are rejected before evaluation.
- Algebraic data types declared with `data`, higher-kinded types with kinds,
  and `deriving (Eq, Ord, Show)`.
- Match exhaustiveness checking: a non-exhaustive match is a type error.
- Single-parameter type classes and instances, including constructor classes
  and superclasses, with built-in Eq, Ord and Show.
- Do-notation, desugared to the `bind` in scope (the prelude Monad by default).
- User-defined operators, fixity declarations, operator sections, backtick
  infix, `.` composition and prefix negation.
- Typed modules: plain, selective, hiding, `as` and qualified imports, export
  lists, `PARLANG_PATH`, an embedded standard library with an implicit prelude
  and an importable `map` module.
- Two evaluators, the surface tree-walking interpreter and the Core CEK
  machine (`--core`), that print the same show text.
- A CLI with dump stages (`--dump --stage parsed|typed|core|lint`,
  `--dump-dot`), Core reduction tracing (`trace`, `trace --raw`),
  `kernel-check` and `--fuel`.
- A surface REPL, a Core REPL and the `parlang-driver` runner binary.
- Safety limits on input size, import depth and nesting depth.
- Nix flake packages for the interpreter, the ParLang book (PDF and EPUB) and
  editor support (`tree-sitter-parlang`, `parlang-nvim`, `parlang-bat-syntax`).

### Added

#### Type system (February 2026)

- Hindley-Milner type inference (Algorithm W), including recursive functions.
- Type annotations and type aliases.
- Closed records with field access.
- Sum types with constructors and pattern matching, including generic types.
- Match exhaustiveness checking.
- Char, Float and Unit types; strings as `List Char` with escape sequences.

#### Core IR and workspace (August 2026)

- Cargo workspace with the `parlang`, `parlang-core` and `parlang-driver` crates.
- Core IR with kinds, types, terms, a prelude, Core Lint and a CEK machine.
- `--core` evaluation, the Core REPL, `--dump --stage` dumps and `trace`.
- `--` line comments and nested `{- -}` block comments.
- The `data` keyword for algebraic data types.
- Order-independent top-level type, constructor and class declarations.

#### Kernel check, book and classes (November 2026)

- The kernel-eligibility predicate and the `kernel-check` subcommand.
- The ParLang book, built with `nix build .#parlang-book` as PDF and EPUB.
- Higher-kinded types and kinds.
- Type classes and instances, with dictionary passing on both evaluators.
- Constructor classes and superclasses.
- Do-notation.

#### Operators, modules and robustness (December 2026)

- User-defined operators, operator sections, backtick infix and fixity
  declarations.
- Typed modules: plain, selective, hiding, `as` and qualified imports, export
  lists, `PARLANG_PATH` and an embedded standard library.
- An implicit prelude with Functor, Applicative and Monad.
- Built-in Show and Ord, and structural Eq, Ord and Show for tuples and records.
- `deriving (Eq, Ord, Show)` on data declarations.
- `--fuel N` step limits on both evaluators, in file mode, the REPL and the driver.
- `.` composition (`infixr 9`) and prefix negation.
- An importable standard `map` module.
- Executable `-- prints:` checks for documentation examples on both evaluators.
- Coverage tooling (`scripts/coverage.sh` with cargo-llvm-cov) and a 90% line
  coverage floor per crate and for the workspace.
- Editor support: a tree-sitter grammar and Neovim and bat syntax packages.

### Changed

- Type checking is mandatory in every mode.
- `type` now declares aliases only; algebraic data types use `data`.
- Comparison operators such as `<` and `>` require an Ord instance.
- A function-valued program result is a type error.
- Show output is identical on the surface and Core evaluators.
- Errors, dumps and traces show source names instead of mangled names.
- Parse errors carry a single `Parse error:` prefix.
- Both evaluators share environments and terms, so memory use and allocation
  grow linearly with the program.
- `trace` streams its steps instead of collecting them.
- Inputs are bounded: 8 MiB per module, import depth 256, parser nesting 1000,
  expression depth 10000, and depth limits for patterns, types and block comments.
- Experimental features added and dropped during 2026 (fixed-size arrays,
  references, a Byte type, ranges and row-polymorphic records) are not part
  of this release.

### Removed

- The `load "file" in e` expression; use top-level `import` instead.
- The `--dump-ast FILE` and `-d FILE` options; use `--dump-dot` (to stdout) or
  `--dump --stage ...` instead.
- Untyped evaluation.

### Fixed

- Parentheses in the display of constructors and patterns.
- Undeclared type variables in constructor payloads are rejected.
- Type aliases are expanded in constructor payloads.
- `()` is accepted as a type atom.
- Showing long strings no longer takes quadratic time.
- A stack overflow when dropping very long lists.
- `trace` prints the traced result as-is, without rewriting names inside it,
  and no longer re-runs the program without a step limit to print it.

### Known limitations

These are planned for after the freeze:

- Constructor operators starting with `:` are reserved but not yet supported.
- Fixity declarations are top-level only; local fixity declarations are not
  supported.
- No constraint simplification; instances are not order-independent.
- Type classes have a single parameter.
- Applied type aliases in data constructor payloads are rejected.
- There is no `Ord Bool` instance.
- String literals are limited to fewer than 10000 characters by the
  expression-depth limit.
- `kernel-check` rejects generalised (polymorphic) functions and callees
  (rule R5); per-instantiation checking is future work.
- `fun` bodies under `let`, `if`, `match` or argument positions are not shared
  by the surface evaluator.
- Ctrl+C at the REPL cannot interrupt a running evaluation.
- There is no language server or formatter yet.

## [0.2.0] - 2026-02-14

Untyped core language: Int and Bool literals, tuples, `let`, `fun`, `rec` with
tail calls, `if`, `match`, `load`, a REPL and DOT output.

[Unreleased]: https://github.com/vansweej/parlang/compare/v0.5.0...HEAD
[0.5.0]: https://github.com/vansweej/parlang/compare/924589e...v0.5.0
[0.2.0]: https://github.com/vansweej/parlang/tree/924589e
