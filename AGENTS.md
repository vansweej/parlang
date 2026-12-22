# AGENTS.md

ParLang: a small ML-alike functional language interpreter in Rust (a 3-crate
Cargo workspace: `crates/parlang` for the surface language—parser, typechecker,
tree-walking evaluator, and CLI/REPL; `crates/parlang-core` for the Core IR; and
`crates/parlang-driver` for the runner binary), edition 2021. Parser built on
the `combine` combinator library; Hindley-Milner (Algorithm W) type inference.

## Build & test

A `flake.nix` is present — prefix all commands with the Nix dev shell, which
pins the Rust toolchain and provides cargo-llvm-cov/clippy/etc:

```bash
nix develop . --command <cmd>
```

Run build and test commands in a memory-contained user scope. `MemoryMax=70%`
leaves headroom for the login session while `CARGO_TARGET_DIR` keeps contained
build artefacts separate:

```bash
systemd-run --user --scope -p MemoryAccounting=1 -p MemoryMax=70% -p MemorySwapMax=0 \
  env CARGO_TARGET_DIR=/tmp/parlang-cargo nix develop . --command cargo test --workspace
```

| Task | Command |
|------|---------|
| Build | `cargo build` |
| Test all | `cargo test --workspace` |
| Single test | `cargo test <test_name>` |
| Single test file | `cargo test --test <file_stem>` (e.g. `--test record_tests`) |
| Lint | `cargo clippy --workspace --all-targets --all-features -- -D warnings` |
| Format | `cargo fmt` |
| Coverage | `bash scripts/coverage.sh` (use `CARGO_TARGET_DIR=/tmp/parlang-llvmcov` and add `RUST_MIN_STACK=67108864` to the wrapper's `env`; see README) |

Pass `--workspace` to test/clippy: `default-members = ["crates/parlang"]` means bare `cargo` commands only cover the `parlang` crate and silently skip `parlang-core` and `parlang-driver`.

Coverage floor: at least 90% line coverage for the workspace and for each crate
(`parlang`, `parlang-core`, `parlang-driver`), measured by `scripts/coverage.sh`
with cargo-llvm-cov, counting `crates/*/src` only, with no source-file exclusions.

**Pre-PR order:** `cargo clippy --workspace --all-targets --all-features -- -D warnings` → `cargo fmt` → `cargo test --workspace` → `bash scripts/coverage.sh` (run the coverage step with `RUST_MIN_STACK=67108864` and `CARGO_TARGET_DIR=/tmp/parlang-llvmcov` in the wrapper's `env`).
The coverage floor is a merge gate: a change that drops the workspace or any crate below 90% must add tests before merging.
Run each command through the contained invocation above.

## Toolchain quirks

- Clippy runs with `pedantic` warnings enabled (`Cargo.toml` `[lints.clippy]`).
  `module_name_repetitions` and `must_use_candidate` are allowed; keep all other
  pedantic lints clean.
- `#![recursion_limit = "512"]` in `crates/parlang/src/lib.rs` is required by the `combine`
  parser — do not lower it.
- The `parlang` binary (`crates/parlang/src/main.rs`) and library
  (`crates/parlang/src/lib.rs`) targets exist, alongside the `parlang-driver`
  runner binary (`crates/parlang-driver/src/main.rs`). The library re-exports
  the full public API from `crates/parlang/src/lib.rs`.

## Running the interpreter

```bash
cargo run                                       # REPL
cargo run -- crates/parlang/examples/simple.par               # run a file
cargo run -- crates/parlang/examples/simple.par --dump-dot > ast.dot  # dump AST as DOT to stdout
cargo run -- crates/parlang/examples/simple.par --dump --stage typed  # dump typed AST as indented text
cargo run -- crates/parlang/examples/simple.par --dump --stage core   # dump elaborated Core term (no lint)
cargo run -- crates/parlang/examples/simple.par --dump --stage lint   # Core lint: prints `lint ok: <type>`
cargo run -- crates/parlang/examples/simple.par --core                # evaluate on Core (prints the show text)
cargo run -- trace crates/parlang/examples/simple.par --fuel 10000    # Core reduction trace (--raw for all steps)
cargo run -- --core                             # Core REPL
cargo run -- repl                               # surface REPL (explicit subcommand)
cargo run -- kernel-check crates/parlang/examples/factorial.par --fn factorial  # kernel eligibility check (rejects: R3)
```

Type checking is **mandatory**: Hindley-Milner inference runs before evaluation
in both the REPL and file/CLI modes, and shapes the expected output of many
integration tests.

## Module map (`crates/parlang/src/`)

| File | Role |
|------|------|
| `ast.rs` | Surface AST: expressions (`Expr`, `BinOp`), `Program`, `Decl`, `ImportDecl`, export items and `StringNames` |
| `parser.rs` | `combine`-based parser; entrypoints `parse_expr()` / `parse_program()` |
| `fixity.rs` | Operator fixities, infix-chain resolution (`resolve_infix`) and the parse-time fixity state (`with_parse_state`, `tolerate`) |
| `depth.rs` | Parse nesting and AST depth caps (`MAX_PARSE_NESTING`, `MAX_AST_DEPTH`, `check_program_depth`) |
| `types.rs` | Type representations (`Type`, `TypeScheme`, `TypeVar`) |
| `typechecker.rs` | Algorithm W inference; entrypoint `typecheck()` |
| `derive.rs` | `deriving` clauses: validates the clause and builds the `Eq`/`Ord`/`Show` instance declarations of a `data` declaration (`validate_deriving`, `derive_instances`), checked by the typechecker |
| `typed_ast.rs` | Typed AST produced by `typecheck_typed` and friends; `typed_program_to_text` renders it |
| `match_coverage.rs` | Sound type-check-time match exhaustiveness checker (`check_match`); non-exhaustive matches are a `NonExhaustiveMatch` type error |
| `elaborate.rs` | Typed AST to Core IR elaborator (`elaborate_program`, `check_elaborated`); see `docs/MODULE_ELABORATE.md` |
| `modules.rs`, `modules/` | Module system: import graph loading (`load_graph`; search path = importer's directory, `PARLANG_PATH`, embedded std), module interfaces, import scopes and export lists |
| `eval.rs` | Tree-walking interpreter; `eval()`, `Value`, `Environment` |
| `pipeline.rs` | Shared surface/Core drivers: `prepare_surface`, `run_core`, `CoreSession`, `dump_core`, `dump_lint`, `trace_core`, `kernel_check`, `link_file_imports` |
| `output.rs` | Renders program output as show text on both evaluators |
| `kind_check.rs` | Surface kind checking for data declarations and type annotations |
| `dictionary.rs`, `dictionary/` | Type-class dictionary insertion and erasure (`program`, `insert`, `evidence`, `show` for built-in Show, `structural` for tuple/record Eq/Ord, `erase`) |
| `elaborate/` | Elaborator helpers: `dictionary.rs` (classes to Core data), `match_compile.rs` (match compilation) |
| `dot.rs` | AST → Graphviz DOT |
| `main.rs` | `clap` CLI + `rustyline` REPL |

`crates/parlang-core/src/` holds the Core IR: `base_type.rs`, `kind.rs`,
`ty.rs`, `term.rs`, `builder.rs`, `prelude.rs`, `error.rs`, `lib.rs`;
`machine.rs` (the CEK machine, the only Core evaluator) with `eval.rs`,
`readback.rs` and `value_display.rs`; `lint.rs` (Core Lint); `eligibility.rs`
(kernel-check); `show_text.rs` (`$show_*` text primitives); `display.rs` and
`dot.rs`. `crates/parlang-driver/src/` contains the runner binary.

## Testing conventions

- Unit tests live in-file under `#[cfg(test)] mod tests`.
- Each integration-test file in `tests/` is a separate crate that links the full
  `combine` parser stack. Prefer extending an existing feature test file over
  adding a new crate, since each additional file multiplies compile-time memory.
  Run a single file with `cargo test --test <stem>` through the contained wrapper.
- `.par` files in `tests/` (e.g. `map_assoc_test.par`) are fixtures loaded by
  tests, not standalone test runners.
- Doc examples in `src/lib.rs` are compiled and run by `cargo test` — keep them
  valid.

## Style (from CONTRIBUTING.md)

- **No `unwrap()`/`panic!` in library code.** Use dedicated error variants
  (`EvalError`, `TypeError`). Panics are acceptable only in tests,
  CLI code, or at invariant assertions (comment why).
- Use **checked arithmetic** (`checked_add`, etc.) for any user-provided values.
- Use `attempt()` in parsers sparingly — it disables the `combine` fast path.
- Prefer pattern matching and early-return `?` over nested `if-let` chains.
- Prefer dedicated error enum variants over generic string errors.

## References

- `README.md` — language syntax and feature reference
- `CONTRIBUTING.md` — full code-quality and PR guidelines
- `docs/ARCHITECTURE.md` — component interaction and design patterns
- `docs/` — type system, per-module deep dives, and example guides
