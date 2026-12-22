# ParLang Architecture

ParLang is a small ML-like functional language with Hindley-Milner type
inference, type classes and a module system. This page explains how a source
file becomes output, and where each stage lives in the code. Language details
are in the linked guides; this page does not repeat them.

## Crates

- `crates/parlang`: surface language: parser, modules, type checker,
  dictionary insertion, elaborator, tree-walking evaluator, CLI and
  REPL. Entry points: `parlang` binary (`src/main.rs`), library
  (`src/lib.rs`), drivers in `src/pipeline.rs`.
- `crates/parlang-core`: Core IR: terms, types, kinds, Core Lint, CEK
  machine, kernel-check rules. Entry points: `lint`, `machine::run`,
  `eval` (thin wrapper over the machine).
- `crates/parlang-driver`: minimal runner binary over the same
  pipeline. Entry point: `parlang-driver <PATH>`.

## The Pipeline

```mermaid
flowchart TD
    Src[source file] --> Parse[parse and fixity]
    Parse --> Link[link imports and prelude]
    Link --> Check[HM type check]
    Check --> Dict[insert dictionaries]
    Dict --> Erase[erase to untyped program]
    Erase --> Eval[surface tree-walking eval]
    Dict --> Elab[elaborate to Core]
    Elab --> Lint[Core Lint]
    Lint --> Cek[CEK machine]
    Eval --> Out[show text output]
    Cek --> Out
```

1. Parse: `parser.rs` builds the AST; `fixity.rs` resolves operator chains
   in a second pass using the declared fixities.
2. Link: `modules.rs` and `modules/graph.rs` load the import graph,
   `modules/link.rs` flattens it into one program with the implicit prelude.
3. Type check: `typechecker.rs` runs Algorithm W, with `derive.rs`,
   `match_coverage.rs` and `kind_check.rs` as helpers.
4. Dictionaries: `dictionary.rs` and `dictionary/program.rs`
   (`insert_dictionaries`) make class evidence explicit.
5. Surface path: `dictionary/erase.rs` (`erase_program`) gives an untyped
   program that `eval.rs` (`eval_program`) runs.
6. Core path: `elaborate.rs` (`elaborate_program`) builds a Core term,
   Core Lint checks it, and `parlang-core` `machine.rs` runs it.
7. Output: `output.rs` renders results (`surface_output`, `core_output`).

## Front End

- Parsing uses the `combine` combinator library; see
  [PARSER_GUIDE](PARSER_GUIDE.md) and [SYNTAX_TREE](SYNTAX_TREE.md).
- Fixity is two-pass: operators are parsed as flat chains, then
  `fixity.rs` (`resolve_infix`) applies precedence and associativity,
  including fixities exported by imported modules.
- `modules/graph.rs` (`load_graph`) walks imports depth first, loads each
  file once and rejects import cycles.
- `modules/source.rs` (`FsSource`) reads files from disk or from the
  embedded standard library (`STD_MODULES`: `prelude.par` and
  `map.par`); `PARLANG_PATH` extends the search path.
- `modules/link.rs` merges all modules into one flat program; a clashing
  name is renamed to `#module.name`, while root and built-in names keep their
  plain spelling. `modules/rename.rs` applies the renaming.
- `modules/interface.rs` computes export interfaces and import scopes;
  `modules/session.rs` keeps module state across REPL inputs.
- The prelude is imported implicitly; see [PRELUDE](PRELUDE.md) and
  [MODULE_MODULES](MODULE_MODULES.md).

## Type Checking

- `typechecker.rs` implements Hindley-Milner inference (Algorithm W) with
  let-generalisation and type classes; see
  [MODULE_TYPECHECKER](MODULE_TYPECHECKER.md) and [MODULE_TYPES](MODULE_TYPES.md).
- `derive.rs` validates `deriving` clauses and builds the `Eq`, `Ord` and
  `Show` instances.
- `match_coverage.rs` rejects non-exhaustive matches as a type error; see
  [EXHAUSTIVENESS_CHECKING](EXHAUSTIVENESS_CHECKING.md).
- `kind_check.rs` infers the kinds of data declarations and checks type
  annotations.
- Type checking is mandatory: every mode runs it before evaluation.

## Two Evaluators

ParLang has two evaluators that must print byte-identical output.

- Surface: `eval.rs` is a tree-walking interpreter over the erased, untyped
  program. See [MODULE_EVAL](MODULE_EVAL.md).
- Core: `parlang-core` `machine.rs` is an iterative CEK machine over the
  elaborated, linted Core term. It is the only Core evaluator. See
  [MODULE_CORE_EVAL](MODULE_CORE_EVAL.md) and
  [CORE_OPERATIONAL_SEMANTICS](CORE_OPERATIONAL_SEMANTICS.md).

Both paths start from the same dictionary-inserted program. On the Core path,
`elaborate/dictionary.rs` turns each class into a `$Dict_C` data type and
each instance into a type abstraction or `letrec`, and
`elaborate/match_compile.rs` compiles matches Maranget style. The
`$show_*` text primitives in `show_text.rs` are shared by both evaluators,
so the evaluators print values the same way.

## Drivers

| Mode | Pipeline functions |
|------|--------------------|
| Run a file | `link_file_imports`, `prepare_surface`, `eval_program_with_fuel`, `surface_output` |
| Run a file with `--core` | `link_file_imports`, `run_core_with_fuel` |
| `--dump --stage typed` | `typecheck_program_typed`, then `typed_program_to_text` or `typed_program_to_dot` |
| `--dump --stage core` | `dump_core` |
| `--dump --stage lint` | `dump_lint` |
| `--dump` or `--dump-dot`, stage `parsed` | AST text or `program_to_dot` |
| `trace` | `trace_core_to` (streaming) |
| `kernel-check` | `kernel_check` |
| Surface REPL | `typecheck_program_output_with_env`, `surface_program`, `eval_program_with_env_and_fuel`, `surface_output` |
| Core REPL | `CoreSession::run_input` |

The shared drivers live in `crates/parlang/src/pipeline.rs`. The
`parlang-driver` binary takes a path, `--dump`/`--dump-dot` with `--stage`,
`--core`, an opt-in `--fuel N` for evaluation, and a `trace` subcommand
(`--fuel`, default 10000, and `--raw`). It
dispatches like file mode in `main.rs`, but has no REPL and no kernel-check.
See [CLI_AND_REPL](CLI_AND_REPL.md).

## Source Map

| File | Role |
|------|------|
| `ast.rs` | Surface expression AST |
| `parser.rs` | `combine` parser, `parse_program` |
| `fixity.rs` | Operator fixities and infix resolution |
| `depth.rs` | Parse nesting and AST depth caps |
| `modules.rs`, `modules/` | Import graph, linking, renaming, interfaces, sources, REPL session |
| `types.rs` | Types, schemes, type variables |
| `typechecker.rs` | Algorithm W inference |
| `derive.rs` | Deriving clauses |
| `match_coverage.rs` | Match exhaustiveness |
| `kind_check.rs` | Kind checking |
| `typed_ast.rs` | Typed AST and its text dump |
| `dictionary.rs`, `dictionary/` | Dictionary insertion, evidence, built-in Show, structural Eq/Ord, erasure |
| `elaborate.rs`, `elaborate/` | Typed program to Core, class dictionaries, match compilation |
| `eval.rs` | Surface tree-walking evaluator |
| `output.rs` | Result rendering for both evaluators |
| `pipeline.rs` | Shared stage drivers |
| `dot.rs` | AST to Graphviz DOT |
| `main.rs` | CLI and REPL |

| parlang-core module | Role |
|---------------------|------|
| `base_type.rs`, `kind.rs`, `ty.rs`, `term.rs` | Core types, kinds and terms |
| `builder.rs` | Term construction helpers |
| `lint.rs` | Core Lint type checker |
| `machine.rs`, `eval.rs` | CEK machine and its thin wrapper |
| `readback.rs`, `value_display.rs` | Turning machine values back into terms and text |
| `show_text.rs` | Shared show-text primitives |
| `eligibility.rs` | Kernel-check rules R1 to R5 |
| `display.rs`, `dot.rs` | Pretty printing and DOT output |
| `error.rs` | Core error types |
| `prelude.rs` | Tiny seed environment used by tests |

## Design Decisions

- The CEK machine is the only Core evaluator: [ADR 0008](adr/0008-core-cek-machine.md).
- Typed programs are elaborated to Core and linted: [ADR 0009](adr/0009-surface-to-core-elaboration.md).
- Type classes are checked by the type checker: [ADR 0013](adr/0013-type-classes.md).
- Classes are compiled by dictionary passing: [ADR 0014](adr/0014-dictionary-passing.md).
- Modules are typed and the prelude is implicit: [ADR 0018](adr/0018-typed-modules-and-prelude.md).
- Ord and Show are built in, with deriving: [ADR 0019](adr/0019-built-in-ord-show-and-deriving.md).

## Limits

- The surface evaluator stops non-tail recursion at depth 4000 with
  `RecursionLimit`; tail calls loop in `eval_with_tco`.
- `--fuel N` is opt-in; there is no default step limit. The surface
  evaluator stops with `StepLimit` after N steps, and `--core` and the
  Core REPL stop with `step limit of N exceeded`.
- Every non-REPL mode of the CLI, and the driver, runs the whole
  pipeline, front end and evaluation, on a 256 MiB stack thread
  (`run_on_evaluator_stack`). The CEK machine itself is iterative.
- `trace` is bounded by its own `--fuel` (default 10000); arithmetic
  on user values is checked.
- The parser keeps at most 1000 nesting levels open
  (`MAX_PARSE_NESTING`), and a parsed tree may be at most 10000 deep
  (`MAX_AST_DEPTH`); both caps live in `depth.rs`.
- One import chain holds at most 256 modules (`MAX_IMPORT_DEPTH`),
  and a source file may be at most 8 MiB (`MAX_MODULE_BYTES`).
- See [ERROR_HANDLING](ERROR_HANDLING.md).

## Testing

- Unit tests sit in each source file under `#[cfg(test)] mod tests`.
- Integration tests are in `crates/parlang/tests/*.rs`; each file is a
  separate crate.
- `examples_execution_tests` runs every example program.
- `scripts/coverage.sh` measures line coverage and enforces the
  coverage floor.
- See [TEST_GUIDELINES](TEST_GUIDELINES.md).

## See Also

- [LANGUAGE_SPEC](LANGUAGE_SPEC.md), [API_REFERENCE](API_REFERENCE.md),
  [MODULE_ELABORATE](MODULE_ELABORATE.md), [MODULE_CORE_LINT](MODULE_CORE_LINT.md),
  [KERNEL_ELIGIBILITY](KERNEL_ELIGIBILITY.md), [MODULE_DOT](MODULE_DOT.md)
- Architecture decision records: [adr/](adr/)
