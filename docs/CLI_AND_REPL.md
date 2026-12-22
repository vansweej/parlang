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

      --fuel <N>
          Stop evaluation after N steps; unlimited when omitted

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
- On the surface evaluator, `--fuel N` stops file mode with
  `Error: step limit exceeded` and the REPL with
  `Evaluation error: step limit exceeded`. It counts AST evaluation steps,
  not CEK steps, so the same N is not comparable across evaluators.
- `--fuel N` is opt-in: `--core` file mode and the Core REPL stop with
  `eval error: step limit of N exceeded` after N machine steps (the REPL
  gives each top-level value and the body a fresh budget). Without it,
  evaluation is unlimited. It conflicts with the dump flags.
- `trace FILE` takes its own `--fuel N` (default 10000) and `--raw`.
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
Internal names are demangled in errors, dumps, trace step listings and kernel-check verdicts, but not in a program's result value or a trace's `result:` line.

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

The parser adds the `Parse error: ` prefix once and the CLI prints the
message unchanged; for a syntax error, combine's own message then begins
`Parse error at <position>`. Trailing junk gives
`Parse error: Unexpected input after expression: ...`. Importing a missing
`nope.par` gives a message starting `module error: module "nope.par"
imported by `.

### Limit Errors

The front ends stop untrusted or runaway input with these messages
(see SECURITY.md for the full list of limits):

- Failed to read file '<f>': file exceeds the size limit of 8388608 bytes
  (input files and modules are limited to 8 MiB; non-regular files give
  not a regular file).
- module error: import chain deeper than 256 modules at <module>.
- Parse error: nesting depth limit of 1000 exceeded (parentheses and
  keyword expressions such as let, if, fun, match and do count together,
  as do nested patterns, parenthesised types, type arrows and nested
  block comments).
- Parse error: expression depth limit of 10000 exceeded.
- A step-limit error when opt-in --fuel N runs out on either evaluator
  (the surface evaluator counts its own evaluation steps, --core counts
  CEK machine steps); trace uses 10000 steps by default.

## The REPL

```bash
parlang          # surface REPL
parlang --core   # Core REPL
```

### Banners and Prompts

The plain REPL prints:

```
ParLang v0.5.0 - A small ML-alike functional language
Type expressions to evaluate them. Press Ctrl+D to exit.

> 1 + 2
```

The Core REPL (`parlang --core`) prints:

```
ParLang v0.5.0 - A small ML-alike functional language
Type expressions to evaluate them. Press Ctrl+D to exit.
Evaluating on the Core CEK machine (--core).

> 1 + 2
```

The test `docs_show_current_banners` pins both banners (it also checks
`README.md`). The version comes from `crates/parlang/Cargo.toml`. Ctrl+C
prints `^C` and discards any pending lines, then shows a fresh prompt.
Ctrl+D exits.

### Entering Input

The REPL uses rustyline. The prompt is `> ` on the first line and `... ` on
continuation lines. After each non-empty line, the REPL parses the input
collected so far with the current fixities. If it parses, the REPL submits
it immediately, so `let x = 41;` submits at once and `let x = 1 in` waits for
more lines. An empty line submits the input even if it does not parse (the
parse error is then printed). An empty first line just shows the prompt
again. History is kept in memory only and stores the first line of each
input.

### Results and Types

Evaluation runs on a worker thread with a large stack. If the input has a
body, the surface REPL prints `Type: <type>` and then the value. If the
input only declares things, it prints `Declarations added.`

```
> let x = 41;
Declarations added.
> x + 1
Type: Int
42
> let same = fun x -> fun y -> x == y;
Declarations added.
> same 1 2
Type: Bool
false
```

Entering `same` alone fails with a message starting
`Type error: no instance for Show`. The input `"hi"` prints `"hi"`. Errors
go to stderr with prefixes such as `Parse error:`, `Module error:`,
`Type error:` and `Evaluation error:`.

### Session State

`ReplState` holds the value environment, type environment, Core session,
fixities and module session. An input is committed only if every stage
succeeds. One exception: before the first import, fixity declarations are
kept even when the rest of the input fails. Later definitions replace
earlier ones. The whole prelude is available, and you can redefine prelude
names.

Fixities apply to later input. After defining `(++)` as subtraction with
`infixr 5 ++;`, the input `10 ++ 3 ++ 2` gives 9. After `infixl 5 ++;`, the
same input gives 5.

### Imports in the REPL

REPL imports resolve from the current working directory.
`import qualified "p" as M` keeps the imported names qualified. Local
definitions hide imported names, but qualified names still reach the import.
A failed import commits nothing and reports an error starting
`Module error:`.

### The Core REPL

The Core REPL is incremental. It never prints a `Type:` line, and it prints
`Declarations added.` for declarations. Parse and import errors use the
same `Parse error:` and `Module error:` prefixes as the surface REPL; its
evaluation-stage prefixes are lowercase:
`type error:`, `dictionary insertion error:`, `elaboration error:`,
`lint error:` and `eval error:`.

```
> let x = 1 / 0;
eval error: division by zero
> x
type error: Unbound variable: x
> data Color = Red | Green;
Declarations added.
> data Color = Blue;
type error: Duplicate type name: Color
```

### Keys

| Key | Effect |
|-----|--------|
| Enter on an empty line | submit the pending input |
| Ctrl+C | print `^C` and discard the pending lines |
| Ctrl+D | print `Goodbye!` and exit with status 0 |

## Inspecting a Program

`run_dump` prints a single stage selected by `--stage`:

```bash
parlang f.par --dump                 # parsed text, fully parenthesised
parlang f.par --dump --stage typed   # typed AST as indented text
parlang f.par --dump --stage core    # elaborated Core term, no lint
parlang f.par --dump --stage lint    # lint ok: <type>
parlang f.par --dump-dot > ast.dot   # Graphviz DOT
```

For a file containing `1 + 2`, `--dump` prints `(1 + 2)` and
`--stage lint` prints `lint ok: Int`. The typed stage uses
`typed_ast::typed_program_to_text`. With `--dump-dot`, the parsed stage
prints a graph starting with `digraph AST` and the typed stage one starting
with `digraph TypedAST`.

## Tracing on Core

```bash
parlang trace f.par              # numbered reductions
parlang trace f.par --raw        # every machine step
parlang trace f.par --fuel 500   # step limit (default 10000)
```

`parlang trace` (via `pipeline::trace_core_to`) prints numbered reductions as `<i>: <term>` (a single
entry may span several lines). With `--raw` it prints every machine step as
`<i>: [<kind>] <state>`. The last line is `result: <output>`. A result that
prints natively is read from the final value of an untraced preflight run
under the same fuel; any other result comes from a further unbounded run.
Steps are streamed only after the preflight succeeds, so a failing trace
prints nothing on stdout. The `result:` line is never
demangled. For `1 + 2`:

```
0: +(1, 2)
1: 3
result: 3
```

If the fuel runs out, it prints `trace error: step limit of <fuel> exceeded`.

## Kernel Check

```bash
parlang kernel-check f.par --fn inc
```

An eligible function prints `eligible: <name>`. A rejected function exits
with status 1 and prints to stderr `rejected: <name>`, followed by one line
per violation in the form `  <id> <rule>: <function>: <node>`. For example,
`crates/parlang/examples/factorial.par --fn factorial` reports
`  R3 recursion: factorial: ...`. An unknown name gives
`kernel-check error: unknown function: <name>`. See KERNEL_ELIGIBILITY.md.

## Import Resolution and PARLANG_PATH

`FsSource::from_env` (`modules/source.rs`) searches for imports in this
order:

1. the importing file's directory;
2. each `PARLANG_PATH` entry (split with `std::env::split_paths`, so
   entries are separated by `:` on Linux; empty entries are skipped);
3. the embedded std library (keys `std:<path>`; the prelude is
   `std:prelude.par` and the finite map is `std:map.par`).

Every non-std module gets the implicit prelude. File mode keeps only the
prelude declarations that the program uses. An import cycle is an error.
The REPL resolves imports from the current directory.

## The parlang-driver Runner

`crates/parlang-driver` builds a runner binary without a REPL or
kernel-check. It accepts a `PATH` argument with `--dump`, `--dump-dot`,
`--stage`, `--core` and an opt-in `--fuel N` (no step limit when
omitted), and the subcommand `trace PATH [--fuel] [--raw]`. It
loads files through `link_file_imports`. Its output matches `parlang`,
including where renamed (linked) names are demangled. Its own error prefixes are
`error: cannot read`; parse errors keep the parser's `Parse error: ` prefix, and other errors are the shared pipeline
messages, for example `module error:`, `type error:` and `eval error:`.
Golden tests are in
`crates/parlang-driver/tests/golden.rs`.

## Source Map

| Concern | Location |
|---------|----------|
| CLI definition | `main.rs`: `Cli` |
| Mode dispatch | `main.rs`: `main`, `wants_repl`, `run` |
| File loading | `main.rs`: `with_file_program`, `run_file` |
| Evaluation path | `main.rs`: `run_program` |
| Dumps | `main.rs`: `run_dump` |
| REPL | `main.rs`: `repl`, `ReplState` |
| Core run | `pipeline.rs`: `run_core` |
| Import linking | `pipeline.rs`: `link_file_imports` |
| Trace | `pipeline.rs`: `trace_core_to` (streaming), `trace_core` |
| Result printing | `output.rs`: `prints_natively`, `surface_output`, `core_output` |
| Import search | `modules/source.rs`: `FsSource::from_env` |

## See Also

- [PARSER_GUIDE.md](PARSER_GUIDE.md) - parser
- [SYNTAX_TREE.md](SYNTAX_TREE.md) - AST
- [MODULE_MODULES.md](MODULE_MODULES.md) - module system
- [PRELUDE.md](PRELUDE.md) - implicit prelude
- [KERNEL_ELIGIBILITY.md](KERNEL_ELIGIBILITY.md) - kernel-check rules
- [CORE_OPERATIONAL_SEMANTICS.md](CORE_OPERATIONAL_SEMANTICS.md) - Core
- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md) - language reference
