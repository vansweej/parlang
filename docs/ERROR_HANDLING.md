# Error Handling

ParLang reports errors by pipeline stage. The type checker catches most
mistakes before any evaluation starts. Every message has two parts: a stage
prefix that names where the error happened, and a message from that stage.

## Overview

A program goes through these stages, in this order:

1. Read the source file.
2. Parse it, including fixity declarations.
3. Load and link modules: the imports plus the implicit prelude.
4. Type check, including match exhaustiveness and the Show requirement on
   the printed result.
5. Insert type class dictionaries; the surface path then erases them back
   to a plain program.
6. Evaluate on the surface evaluator. With `--core`, three stages replace
   this one: elaboration to Core, Core lint, and Core evaluation.

Each stage has its own error type. There is no single unified error enum:

- Parse: plain `String` messages and `FixityError` (`fixity.rs`).
- Modules: `ModuleError` (`modules.rs`).
- Types: `TypeError` (`typechecker.rs`).
- Dictionaries: `DictError` and `EraseError` (`dictionary`).
- Surface evaluation: `EvalError` (`eval.rs`).
- Core: `ElabError`, `LintError` and the Core `EvalError`.

## Error Prefixes

The `parlang` binary in file mode uses these prefixes:

```text
Failed to read file '<f>': ...
Parse error: ...
module error: ...
type error: ...
dictionary insertion error: ...
dictionary erasure error: ...
Error: ...
```

The last prefix, `Error: `, covers surface evaluation errors and evaluator
worker failures. With `--core`, three more prefixes can appear:

```text
elaboration error: ...
lint error: ...
eval error: ...
```

`dictionary erasure error: ` does not occur with `--core`.

Other modes use their own spellings:

- Surface REPL: `Parse error: `, `Module error: `, `Type error: ` and
  `Evaluation error: `, plus the lowercase dictionary prefixes.
- Core REPL: `Parse error: ` and `Module error: `, then the lowercase
  pipeline prefixes such as `type error: `, `elaboration error: `,
  `lint error: ` and `eval error: `.
- `trace` and `kernel-check`: the file-mode prefixes for reading,
  parsing, modules, types and dictionaries, the lowercase Core prefixes,
  and their own `trace error: ` or `kernel-check error: `.
- `parlang-driver`: `error: cannot read`, the parser's own `Parse error: `
  and `eval error: `; other stage
  messages keep their usual lowercase prefixes.

With no file argument, `parlang` starts the REPL instead.
File mode, `trace` and `kernel-check` demangle linked names in errors, dumps,
trace step listings and kernel-check text; program results and the trace's
`result:` line are printed verbatim.
`parlang-driver` does the same.

## Exit Status and Output

- `parlang` prints every error to stderr and exits with status 1, whatever
  the error kind.
- A successful run prints its result to stdout and exits with status 0.
- The REPL prints the error to stderr and keeps running.
- `parlang-driver` returns a failure exit code on any error.

## Parse Errors

Parse errors are plain strings. The `Parse error: ` prefix is added once,
by the parser; the CLI, the REPL and `parlang-driver` print the message
unchanged. For a syntax error, combine's own message then begins
`Parse error at <position>`:

```text
Parse error: Parse error at <position>
...
```

Trailing input after a complete program is reported like this:

```text
Parse error: Unexpected input after expression: '<rest>'
```

Fixity mistakes are also parse errors. Declaring the same operator twice
gives a message containing `duplicate fixity declaration for <op>`. Mixing
two operators of equal precedence that do not share an associativity gives
a one-line message that names both operators and ends with
"... without a shared associativity; add parentheses".

A syntax error in a file that has imports is still a `Parse error: `, but
a fixity error in such a file is reported as a module error.
A syntax error inside an imported module is a module error instead (see
the `Parse` variant below).

## Module Errors

Loading and linking imports fails with `module error: ` (`Module error: ` in
the REPL). The `ModuleError` enum has 14 variants:

- `NotFound`: module "path" imported by an importer was not found; the
  message lists the searched places: the importer's directory,
  `PARLANG_PATH` and the standard library.
- `Read`: cannot read module m, followed by the reason, for example
  not a regular file or file exceeds the size limit of 8388608 bytes
  (modules are limited to 8 MiB; see SECURITY.md).
- `Parse`: in module m, followed by the parser message.
- `Cycle`: import cycle, shown as a chain such as `a -> b -> a`.
- `ImportTooDeep`: import chain deeper than 256 modules at m; an import
  chain may hold at most 256 modules, the root included.
- `FixityConflict`: conflicting fixities for an imported operator.
- `NotExported`: an import names something the module does not export.
- `UnknownExport`: a module exports a name that is not in scope.
- `UnknownAlias`: a module re-exports an alias that no import defines.
- `AmbiguousExport`: an export names entities from more than one module.
- `NotInScope`: a module uses a name that is not in scope.
- `AmbiguousName`: a name is ambiguous between imports.
- `UnknownQualifier`: a qualifier matches no import alias.
- `ImportedRedefinition` (REPL only): an input redefines an imported name.

For example, importing a missing file:

```parlang
-- nope.par does not exist
import "nope.par";
1
```

```text
module error: module "nope.par" imported by ...
```

An import list that leaves out a constructor makes that constructor
unavailable. The message names the importing module:

```parlang
import "prelude.par" (List(..));
Some 1
```

```text
module error: ... uses Some, which is not in scope
```

## Type Errors

Type checking is mandatory and runs before evaluation. Unbound variables,
missing record fields, wrong tuple indexes, applying a function to the wrong
type and non-exhaustive matches are all type errors. ParLang reports them
before any code runs. Common messages:

```text
type error: Unbound variable: x
type error: Cannot unify types: Int and Bool
type error: Occurs check failed: ...
type error: Non-exhaustive match: missing ...
type error: Field 'f' not found. Available fields: ...
type error: Expected record type, got ...
type error: Tuple index ...
type error: Constructor 'C' expects ...
```

For example, adding a Bool to an Int:

```parlang
-- Int and Bool do not unify
true + 1
```

The printed result of a program must have a Show instance. A program whose
result is a function fails with a message that starts `no instance for Show`.
The surface REPL spells the prefix `Type error: `.

`TypeError` has 37 variants. See the
[Type Checker Module](MODULE_TYPECHECKER.md) for the full table, and
[Exhaustiveness Checking](EXHAUSTIVENESS_CHECKING.md) for match coverage.

## Run-Time Errors

A well-typed program can still fail while it runs. On the surface evaluator
(file mode prefix `Error: `, REPL prefix `Evaluation error: `) these errors
can happen:

- `Division by zero`: an Int divided by 0, or a Float divided by 0.0.
- Integer overflow in addition, subtraction, multiplication or division.
  Division overflows when the minimum Int is divided by -1. The message
  carries an inner prefix of its own.
- `recursion limit exceeded`: evaluation nested more than 4000 levels
  deep, usually from deep non-tail recursion.
- `step limit exceeded`: the opt-in `--fuel N` budget ran out.

```parlang
-- Int addition that overflows
9223372036854775807 + 1
```

```text
Error: Type error: Integer overflow in addition
```

Evaluation runs on a worker thread with a 256 MiB stack. If the worker
cannot start or panics, the message is `failed to spawn evaluator worker: ...`
or `evaluator worker panicked`.

With `--core`, the Core evaluator reports `eval error: ` followed by
`integer division by zero` or `integer arithmetic overflow`; it runs
without a step limit unless `--fuel N` is given, and then reports
`eval error: step limit of N exceeded` when the budget runs out.
`trace` reports `trace error: step limit of N exceeded` when it runs out
of fuel.

## Internal Errors

Some error variants only guard invariants: once a program has passed type
checking, they should never appear. They include the evaluator's
`UnboundVariable`, `FieldNotFound`, `IndexOutOfBounds`,
`PatternMatchNonExhaustive` and type mismatch variants, all `DictError` and `EraseError` values, and on the Core
path most `ElabError` and `LintError` values. Reaching one of these is a
bug in ParLang. Please report it with the program that triggers it.

## The REPL After an Error

The REPL commits an input only if every stage succeeds. Type checking runs
on a copy of the session, and the environments are updated only after
evaluation succeeds. A failed definition therefore leaves no trace:

```text
> let x = 1 / 0;
eval error: integer division by zero
> x
type error: Unbound variable: x
```

This transcript is from the Core REPL. There is one exception: until an
input has imported a module, fixity declarations are kept even if the input
fails. Ctrl+C at the prompt prints ^C and discards the pending lines. It
cannot interrupt an evaluation that is already running.

## Handling Errors from Rust

The pipeline functions in `crates/parlang/src/pipeline.rs` return
`Result<_, String>`. The string already carries the stage prefix, so
embedders can print it as is:

- `link_file_imports` links the imports and the implicit prelude. It
  returns `Ok(None)` only when the source has no imports and does not
  parse; call `parse_program` on it to get the parse error.
- `prepare_surface` type checks and inserts dictionaries. Then run
  `eval_program` through `run_on_evaluator_stack`.
- `run_core` runs a program end to end on Core.
- `CoreSession::run_input` evaluates input incrementally.

For typed errors, `TypeError`, `EvalError`, `EvaluatorStackError` and
`ElabError` are re-exported from the `parlang` crate root. `ModuleError`,
`FixityError`, `DictError` and `EraseError` live in their modules. The Core
errors come from `parlang_core`.

## Testing

Error behaviour is tested in these places:

- `crates/parlang/tests/cli_tests.rs`: prefixes and exit status.
- `crates/parlang/tests/overflow_tests.rs`: checked arithmetic.
- `crates/parlang/tests/type_inference_tests.rs`: type errors.
- `crates/parlang/tests/exhaustiveness_tests.rs`: match coverage.
- Unit tests in `main.rs` and `pipeline.rs`: REPL rollback and modules.
- `crates/parlang-driver/tests/golden.rs`: driver output.

## See Also

- [CLI and REPL](CLI_AND_REPL.md)
- [Type Checker Module](MODULE_TYPECHECKER.md)
- [Modules](MODULE_MODULES.md)
- [Exhaustiveness Checking](EXHAUSTIVENESS_CHECKING.md)
- [Type System](TYPE_SYSTEM.md)
- [Core Evaluator](MODULE_CORE_EVAL.md)
- [Test Guidelines](TEST_GUIDELINES.md)
- [Security](SECURITY.md)
- [Contributing](../CONTRIBUTING.md)
