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
- `parlang-driver`: `error: cannot read`, `parse error: ` (which doubles
  the parser's own `Parse error: `) and `eval error: `; other stage
  messages keep their usual lowercase prefixes.

With no file argument, `parlang` starts the REPL instead.
File mode, `trace` and `kernel-check` show linked names with their original
spelling. `parlang-driver` does not demangle them.

## Exit Status and Output

- `parlang` prints every error to stderr and exits with status 1, whatever
  the error kind.
- A successful run prints its result to stdout and exits with status 0.
- The REPL prints the error to stderr and keeps running.
- `parlang-driver` returns a failure exit code on any error.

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
