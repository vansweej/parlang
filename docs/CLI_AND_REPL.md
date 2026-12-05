# CLI and REPL Guide

This guide covers the `parlang` command-line tool: its modes, flags, output
and errors. The code lives in `crates/parlang/src/main.rs` (CLI and REPL),
`crates/parlang/src/pipeline.rs` (stages) and `crates/parlang/src/output.rs`
(how results are printed).

## Overview

`parlang` has five modes:

- **REPL**: runs when there is no file and no subcommand, or with `repl`.
- **File mode**: `parlang FILE` typechecks and evaluates a program.
- **Dumps**: `--dump` / `--dump-dot` print an intermediate stage.
- **Trace**: `parlang trace FILE` prints Core reduction steps.
- **Kernel check**: `parlang kernel-check FILE --fn NAME` checks a function
  against the kernel eligibility rules.

```mermaid
flowchart TD
    A["main"] --> B{"wants_repl"}
    B -->|"yes"| R["repl"]
    B -->|"no"| C["run"]
    C --> T["run_trace"]
    C --> K["run_kernel_check"]
    C --> F["run_file"]
    F --> P["run_program"]
    P --> D["run_dump"]
    P --> E["pipeline::run_core"]
    P --> S["surface eval"]
```

`wants_repl` returns true for the `repl` subcommand, or when there is no
subcommand and no file. Otherwise `run` dispatches to the subcommand or to
file mode.

## Command-Line Reference

```
$ parlang --help
A small ML-alike functional language

Usage: parlang [OPTIONS] [FILE] [COMMAND]

Commands:
  repl          Start interactive REPL
  trace         Trace a program's evaluation on the Core CEK machine
  kernel-check  Check whether a top-level function is kernel-eligible (slice 8 predicate)
  help          Print this message or the help of the given subcommand(s)

Arguments:
  [FILE]
          Input file to execute (.par file)

Options:
      --dump
          Dump the AST as text IR to stdout, then exit (skips evaluation)

      --dump-dot
          Dump the AST as Graphviz DOT to stdout, then exit (skips evaluation)

      --stage <STAGE>
          Pipeline stage to dump: `parsed` (default), `typed`, `core` or `lint` (requires --dump or --dump-dot)

          Possible values:
          - parsed: The AST straight from the parser
          - typed:  The type-annotated AST after Hindley-Milner inference
          - core:   The elaborated Core term (elaboration only, no Core lint)
          - lint:   The elaborated Core term checked by Core lint

      --core
          Evaluate on the Core CEK machine instead of the surface evaluator (file mode or REPL); redundant with the trace subcommand, which always runs on Core

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

The test `cli_doc_shows_current_help` in `crates/parlang/src/main.rs` pins
this block. When the CLI changes, regenerate the block from the test's
failure message.

Flag rules (checked by clap):

- `--dump` and `--dump-dot` require `FILE` and conflict with each other.
- `--stage <STAGE>` requires `--dump` or `--dump-dot`. Values: `parsed`
  (default), `typed`, `core` (elaborated Core, not linted) and `lint` (Core
  checked by the lint).
- `--core` conflicts with the dump flags. It works in file mode and in the
  REPL: `parlang --core` and `parlang --core repl` both start the Core REPL.
  `parlang --core trace f.par` is accepted. `parlang f.par --core --dump` is
  rejected.
- `trace FILE` takes `--fuel N` (default 10000) and `--raw`.
- `kernel-check FILE` requires `--fn NAME`.
- `-h`/`--help` and `-V`/`--version` (prints the crate version).

## Running a File

```bash
parlang crates/parlang/examples/simple.par         # prints 20
parlang crates/parlang/examples/simple.par --core  # same, on Core
```

`run_file` calls `with_file_program`. That function reads the file and calls
`pipeline::link_file_imports`, which links the file's imports and the
implicit prelude. If linking returns nothing (the lenient outline parse finds no imports
and the program does not parse), it falls back to `parse_program` to report the parse error.
Internal names are demangled in output and errors.

`run_program` then picks a path:

- dump flags: `run_dump`;
- `--core`: `pipeline::run_core` typechecks, elaborates, runs the Core lint
  (`check_elaborated`), evaluates on the CEK machine and formats the result
  with `output::core_output`;
- otherwise: `pipeline::prepare_surface`, then `eval_program` on a large
  evaluator stack, then `output::surface_output`.

The result text is printed followed by a newline. For example, a file
containing `1 + 2 * 3` run with `--core` prints `7`.

## Program Output

`output::prints_natively` decides how a result is printed. Values of type
`Int`, `Bool`, `Char`, `Float`, `Unit` and `Ordering`, and tuples or
non-empty records built only from those types, print directly (the same
text as `show`). Any other result prints its `show` text, so a String
result appears quoted while a result such as `Some 1` prints `Some 1`
(see `crates/parlang/examples/hkt.par`). The surface
evaluator and the Core evaluator print identical text.

```parlang
show 42                       -- prints: "42"
show (compare 2 1)            -- prints: "GT"
show (Cons 1 (Cons 2 Nil))    -- prints: "[1, 2]"
show (1, 2)                   -- prints: "(1, 2)"
show { b: true, a: 1 }        -- prints: "{a: 1, b: true}"
"hi"                          -- prints: "hi"
```

Record fields are sorted. A `Char` prints quoted, for example `'a'`.

If the result type has no `Show` instance (a function, for example), the
typechecker reports `no instance for Show ...` before anything runs. If the
value does not have the shape its type implies, you get `output error: ...`.
In surface file mode this appears as `Error: output error: ...`.

## Errors and Exit Status

On success the exit status is 0. On failure file mode prints one line to
stderr and exits with status 1. The prefix shows which stage failed; the
main ones are:

| Prefix | Cause |
|--------|-------|
| `Failed to read file '<f>': ...` | the file cannot be read |
| `Parse error: ...` | syntax error (also in a file with imports) |
| `module error: ...` | import resolution or linking (including names not in scope) |
| `type error: ...` | type inference |
| `dictionary insertion error:` / `elaboration error:` / `lint error:` / `eval error:` | `--core` stages |
| `Error: ...` | surface runtime error |
| `trace error:` / `kernel-check error:` | the `trace` and `kernel-check` subcommands |

The CLI adds its own prefix to the parser's message, so syntax errors
currently begin `Parse error: Parse error: `. Trailing junk gives
`Parse error: Unexpected input after expression: ...`. Importing a missing
`nope.par` gives a message starting `module error: module "nope.par"
imported by `.

## See Also

- [PARSER_GUIDE.md](PARSER_GUIDE.md) - parser
- [SYNTAX_TREE.md](SYNTAX_TREE.md) - AST
- [MODULE_MODULES.md](MODULE_MODULES.md) - module system
- [PRELUDE.md](PRELUDE.md) - implicit prelude
- [KERNEL_ELIGIBILITY.md](KERNEL_ELIGIBILITY.md) - kernel-check rules
- [CORE_OPERATIONAL_SEMANTICS.md](CORE_OPERATIONAL_SEMANTICS.md) - Core
- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md) - language reference
