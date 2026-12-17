# ParLang API Reference

This page lists the public Rust library API of the `parlang` crate, plus a
short section on the `parlang-core` crate. It is for embedders and for
contributors who want to find their way around the code. It gives short
descriptions and file pointers rather than full type definitions. The source
and its doc comments are the authoritative reference.

Every front end runs the same mandatory pipeline: parse, link the imports
and the prelude, type check (Hindley-Milner), insert dictionaries, then
evaluate. Evaluation runs on either the surface tree-walking evaluator or the
Core CEK machine. See docs/ARCHITECTURE.md for how the stages fit together.

## Quick Start

The shortest correct way to run a source string end to end is to link it
and then hand it to the Core runner:

```rust
use std::path::Path;

use parlang::{parse_program, pipeline};

fn run(src: &str) -> Result<String, String> {
    let linked = pipeline::link_imports(Path::new("."), None, src)?;
    let program = match linked {
        Some(linked) => linked.program,
        None => parse_program(src)?,
    };
    pipeline::run_core(&program)
}
```

`run_core` returns the printed result followed by a newline. To run the
surface evaluator instead, call `pipeline::prepare_surface`. Then call
`eval_program` and `output::surface_output` inside `run_on_evaluator_stack`.
Run all of them inside the closure, because `Value` is not `Send`.

## Crate Root Re-exports

`crates/parlang/src/lib.rs` makes these items available at the crate root.

| Module | Items | Purpose |
|--------|-------|---------|
| `ast` | `Expr`, `BinOp`, `Decl`, `Program`, `ImportDecl`, `ImportItem`, `ImportList`, `ExportItem`, `Members`, `StringNames` | Untyped surface syntax tree |
| `parser` | `parse_expr`, `parse_program`, `parse_program_with_fixities` | Source text to AST |
| `typechecker` | `typecheck`, `typecheck_program`, `typecheck_program_with_env`, `typecheck_typed`, `typecheck_program_typed`, `typecheck_program_typed_with_env`, `TypeEnv`, `TypeError` | Algorithm W inference |
| `types` | `Type`, `TypeScheme`, `TypeVar`, `Constraint` | Type representations |
| `typed_ast` | `TypedProgram`, `TypedDecl`, `TypedExpr`, `TypedExprKind`, `TypedMatchArm`, `TypedPattern`, `TypedPatternKind`, `typed_program_to_text` | Typed tree and its text dump |
| `elaborate` | `elaborate_program`, `check_elaborated`, `Elaborated`, `ElabError` | Typed AST to Core IR |
| `eval` | `eval`, `eval_program`, `eval_program_with_env`, `extend_env_with_program`, `extract_bindings`, `run_on_evaluator_stack`, `Environment`, `Value`, `EvalError`, `EvaluatorStackError`, `EVALUATOR_STACK_SIZE` | Surface tree-walking evaluator |
| `dot` | `program_to_dot`, `typed_program_to_dot` | Graphviz DOT dumps |

These public modules have no root re-exports and must be reached through
their path: `pipeline`, `output`, `modules`, `dictionary`, `fixity`,
`match_coverage`. The `derive` and `kind_check` modules are private.

## The pipeline Module

`crates/parlang/src/pipeline.rs` contains the shared driver code that the
CLI, the REPL and the driver binary use. Every function returns
`Result<_, String>`; most error messages start with the stage name (for
example `type error:` or `lint error:`).

| Function | Purpose |
|----------|---------|
| `link_imports(base_dir, root_key, contents)` | Load and link imports and the prelude; returns `Option<Linked>` |
| `link_file_imports(path, contents)` | Same, keyed by the canonical file path |
| `prepare_surface(program)` | Type check for output; returns the runnable program and the body type |
| `surface_program(program, typed, env)` | Insert dictionaries and erase back to an untyped program |
| `core_of_program(program)` | Type check, elaborate and lint; returns `Elaborated` |
| `run_core(program)` | Full Core run; returns the printed result |
| `CoreSession::run_input(program)` | One Core REPL input; returns the optional output and the next session |
| `dump_core(program, dot)` | Elaborated Core term as text or DOT, skipping lint |
| `dump_lint(program, dot)` | Run Core Lint and print `lint ok: <type>`, or output DOT |
| `trace_core(program, fuel, raw)` | Numbered Core reduction trace, limited by fuel |
| `trace_core_to(program, fuel, raw, emit)` | Streams the trace entries to `emit` after a preflight; returns the `result:` line |
| `kernel_check(program, name)` | Kernel eligibility of one top-level function |

`link_imports` and `link_file_imports` return `None` when the program has no
imports and does not parse. In that case, the caller reports the parse error.

## Parsing

`parse_program(&str) -> Result<Program, String>` parses a whole program. It
does not resolve imports. `parse_expr` parses a single expression.
`parse_program_with_fixities` parses with operator fixities that come from
imported modules. Fixity declarations and infix-chain resolution are in
`fixity.rs`. The parser is built on `combine` and is in
`crates/parlang/src/parser.rs`.

## Modules and Linking

`crates/parlang/src/modules.rs` and `modules/` contain the import system.

| Item | Purpose |
|------|---------|
| `load_graph`, `ModuleGraph`, `LoadedModule`, `ROOT_KEY` | Load the import graph |
| `link`, `Linked` | Flatten a graph into one `Program` (field `program`) |
| `Session`, `Pending` | Incremental module state for the REPL |
| `ModuleSource`, `FsSource`, `MemorySource` | Where module text comes from |
| `search_path_from` | Build the search path from `PARLANG_PATH` |
| `ModuleError` | Import graph, parse, fixity, export and name-resolution errors |

Modules are looked up in this order: the importer's directory, then
`PARLANG_PATH`, then the embedded standard library. Every module outside the
standard library imports the prelude implicitly.

## Type Checking

Type checking is mandatory in every front end. `typecheck_program` returns
the type of the program body. The `_typed` variants return a `TypedProgram`.
The `_with_env` variants check against a caller-owned `TypeEnv`, which the
REPL uses to carry state from one input to the next. Errors are `TypeError`
values. For the full list, see the Type Errors section of
docs/MODULE_TYPECHECKER.md. Match exhaustiveness is checked by
`match_coverage::check_match`.

## Dictionaries and Elaboration

Type classes are compiled to dictionary passing.
`dictionary::insert_dictionaries(typed, env)` rewrites a typed program to
pass dictionaries explicitly. `dictionary::erase_program` turns it back into
an untyped `Program`, and its errors are `EraseError`.
`elaborate_program(&TypedProgram)` produces an `Elaborated` Core program,
and its errors are `ElabError`. `check_elaborated` runs Core Lint on that
program. See docs/MODULE_ELABORATE.md.

## Evaluation

`eval(expr, env)` and `eval_program(program, env)` run the surface
evaluator. Neither of them type checks, links imports or loads the prelude.
An embedder must first link (`pipeline::link_imports`), then type check and
insert dictionaries (`pipeline::prepare_surface`). The alternative is to
call `pipeline::run_core`. `eval_program_with_env` also returns the
resulting environment. For a program without a body, it returns `Int(0)`.

| Value variant | Meaning |
|---------------|---------|
| `Int`, `Bool`, `Char`, `Float` | Primitive values |
| `Closure` | Function with its captured environment |
| `RecClosure` | Recursive function that refers to itself |
| `PeeledClosure` | Partially applied function that shares its body |
| `Tuple` | Tuple of values |
| `Record` | Record of named fields |
| `Variant` | Data constructor applied to its arguments |

`Environment` is a chain of frames with a shared parent (`Rc`) and a
fallback frame. It also contains the constructor registry. Use `new`,
`bind`, `extend`, `lookup` and `register_constructor`.

| EvalError variant | Meaning |
|-------------------|---------|
| `UnboundVariable` | Name not in scope |
| `TypeError` | Runtime type mismatch, also used for integer overflow |
| `DivisionByZero` | Int or Float division by zero |
| `UnresolvedImport` | Import reached the evaluator without being linked |
| `IndexOutOfBounds` | Tuple projection or show-primitive index out of range |
| `FieldNotFound` | Record has no such field |
| `RecordExpected` | Field access on a value that is not a record |
| `UnknownConstructor` | Constructor not registered |
| `ConstructorArityMismatch` | Wrong number of constructor arguments |
| `PatternMatchNonExhaustive` | No match arm applied |
| `RecursionLimit` | Evaluation depth guard tripped |
| `StepLimit` | Opt-in step budget (`--fuel`) exhausted |
| `ClassesNotExecutable` | Class declarations reached the evaluator |

The evaluator recurses natively. `run_on_evaluator_stack` runs a closure on
a thread with `EVALUATOR_STACK_SIZE` (256 MiB) of stack and returns
`EvaluatorStackError` if the thread cannot be spawned or panics.

## Output

`crates/parlang/src/output.rs` produces the text of a program result. Both
evaluators use it. Both output functions return a Result with the text.

| Function | Purpose |
|----------|---------|
| `surface_output(&Value, &Type)` | Show text of a surface value |
| `core_output(&parlang_core::Value, &Type)` | Show text of a Core value |
| `prints_natively(&Type)` | Whether a type prints without a Show instance |

## parlang-core

The `parlang-core` crate contains the Core IR, its CEK machine and Core
Lint. See `crates/parlang-core/src/lib.rs`.

| Area | Main re-exports |
|------|-----------------|
| Terms and types | `Term`, `Type`, `BaseType`, `Kind`, `Alt`, `Lit` |
| Building | `BuildError`, `BuildResult` |
| Evaluation | `eval`, `run`, `trace`, `Machine`, `Value`, `Environment`, `EvalError`, `EvalResult` |
| Tracing | `TraceStep`, `StepKind`, `StepOutcome`, `reduction_terms`; streaming `machine::trace_with` |
| Lint | `lint`, `LintEnv`, `LintError`, `DataCon`, `DataType` |
| Prelude | `prelude`, `prelude_env`, `PreludeError` |
| Kernel check | `check_function`, `Report`, `Rule`, `Violation`, `EligibilityError` |
| Display | `core_to_dot` |

## Errors at a Glance

| Stage | Error type |
|-------|------------|
| Parse | `String` |
| Modules | `ModuleError`, shown as `module error:` in `pipeline` |
| Type check | `TypeError` |
| Dictionaries | `DictError` (insertion), `EraseError` (erasure) |
| Elaboration and lint | `ElabError` |
| Surface evaluation | `EvalError`, `EvaluatorStackError` |
| Core evaluation | `parlang_core::EvalError` |
| Pipeline functions | `String`, usually prefixed with the stage name |

See docs/ERROR_HANDLING.md for messages and examples.

## See Also

- docs/ARCHITECTURE.md: components and how data moves between them
- docs/MODULE_EVAL.md: details of the surface evaluator
- docs/MODULE_TYPECHECKER.md: type inference and type errors
- docs/MODULE_ELABORATE.md: elaboration to Core
- docs/ERROR_HANDLING.md: error messages
