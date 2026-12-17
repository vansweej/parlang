# Security and Resource Limits

This guide describes what a ParLang program can and cannot do, which
resource limits the interpreter enforces, and how to run programs you do
not trust.

## Threat Model

The interpreter, its embedded standard library and the operator who starts
it are trusted. ParLang source programs, including every module they
import, are untrusted input. The goal is that an untrusted program cannot
act on the host beyond what this guide states, and that it fails with a
reported error rather than undefined behaviour. No crate in the workspace
uses unsafe code.

## What a Program Can Do

ParLang has no runtime I/O. No builtin reads or writes files, reads the
environment, opens network connections or starts processes. Evaluation is
pure: a program computes a value, and the front end prints it. Files are
read only by the front ends themselves: the CLI reads its input file, the
parlang-driver binary reads its input file, and the module loader reads
imported modules before type checking starts.

## Imports and File Access

Imports are resolved at load time, before any evaluation, in this order:

1. the directory of the importing file (for the root program, the
   canonical parent directory of the input file; for the REPL, the
   current working directory);
2. each entry of the PARLANG_PATH environment variable, split with the
   platform path separator; empty entries are skipped;
3. the embedded standard library, which holds prelude.par and map.par
   under keys prefixed with std:.

A disk candidate is the search directory joined with the import path. The
loader does not restrict that path: an absolute import path replaces the
search directory, .. components are not filtered, symlinks are followed
by canonicalisation, and any extension is accepted. There is no sandbox
root. An imported module can therefore name any file the user running
the interpreter can read. Such a file must still parse as ParLang to be
loaded; otherwise loading fails with a parse error naming the module,
and the parser message may quote the unexpected input.

Each module is loaded once per run, keyed by its canonical path. Import
cycles are rejected with a cycle error, missing modules with a not-found
error and unreadable files with a read error. The REPL loads each module
once per session.

Every file the front ends read (the CLI input file, the parlang-driver
input file and each imported module, including modules imported at the
REPL) must be a regular file of at most 8 MiB (MAX_MODULE_BYTES, 8388608
bytes). Directories, devices and FIFOs are rejected with the message not
a regular file, and a larger file fails with file exceeds the size limit
of 8388608 bytes. The limit is also enforced while reading, so a file
that grows after the check is still rejected.

An import chain may hold at most 256 modules, the root included
(MAX_IMPORT_DEPTH), in files and at the REPL alike. Loading a module past
that depth fails with the module error import chain deeper than 256
modules at <module>. This bounds the loader's recursion.

Recommendations for untrusted code: start the interpreter from a
controlled working directory, set PARLANG_PATH explicitly (or unset it),
and run it inside a container or sandbox that exposes only the files the
program needs.

## Resource Limits

| Limit | Value | Applies to |
|-------|-------|------------|
| File size | 8 MiB, regular files only | CLI and parlang-driver input files, every imported module (also at the REPL) |
| Import chain depth | 256 modules, root included | module loader, files and REPL |
| Parser nesting | 1000 open levels (expressions, patterns, types, block comments) | parser, all front ends |
| Expression depth | 10000 levels | every parsed program, all front ends |
| Recursion depth | 4000 non-tail frames | surface evaluator (the Core machine keeps its continuation on the heap) |
| Step limit | opt-in --fuel N on both evaluators; trace defaults to 10000 | surface evaluator, Core machine, trace |
| Stack | 256 MiB evaluator thread | parser, type checker, elaborator, lint and both evaluators |
| Time | none; bound it with --fuel or OS limits | all |
| Memory | none; bound it with OS limits | all |

The surface evaluator counts non-tail evaluation depth and stops with the
error recursion limit exceeded when it reaches 4000. Tail calls run in a
loop and do not grow the depth; top-level let bindings start again at
depth zero. The CLI, the REPL worker and parlang-driver run the surface
evaluator on a dedicated thread with a 256 MiB stack. With --fuel N the
surface evaluator also stops with step limit exceeded after N evaluation
steps (each expression evaluation and each tail-call iteration counts).
The surface evaluator counts AST evaluation steps, not CEK steps, so the
same N is not comparable across evaluators.

The Core machine (the --core flag and the Core REPL) keeps its
continuation in a heap vector and by default runs without a step limit, so a
divergent program loops forever and a deep one grows memory without
bound. The trace subcommand always passes fuel (default 10000). --core
file mode and the Core REPL, on both binaries, pass it only when --fuel N
is given, and then stop with eval error: step limit of N exceeded.
Dropping long runtime values and environment chains is iterative on both
evaluators, so tearing down a large result cannot overflow the stack.

The CLI and parlang-driver run every pass (parse, module loading, type
check, elaboration, lint, dumps, trace and kernel-check) on the 256 MiB
evaluator thread, and the REPL runs its line-completeness parse there
too. The nesting and expression depth limits below keep every recursive
front-end pass within that stack; calibration tests run input at the
limits through the CLI on both evaluators.

The parser keeps at most 1000 levels open at once.
Parentheses and keyword expressions (let, if, fun, match, do) count
together, so more than 999 nested parentheses, or more than about 1000
nested let ... in or curried fun levels, fail with Parse error: nesting
depth limit of 1000 exceeded. After parsing, every expression tree may
be at most 10000 levels deep, measured without recursion. Deeper trees,
which flat syntax such as long string literals, operator chains and
applications can build, fail with Parse error: expression depth limit of
10000 exceeded, and operator chains of 10000 or more operands are
rejected the same way. Patterns, type annotations and block comments
share the same 1000-level budget: every nested pattern, parenthesised
type and nested block comment opens one level, and an arrow chain opens
one level per arrow, so an arrow type of 1000 or more arrows is
rejected too. A block comment written inside an expression that already
has 1000 open levels is rejected the same way.

## Arithmetic

Integer arithmetic on the surface evaluator is checked. Overflow is
reported as a TypeError evaluation error whose message reads Type error:
Integer overflow in ..., and division by zero is a DivisionByZero
error for Int and Float. The Core machine reports DivisionByZero
(message: division by zero) and ArithmeticOverflow; float
division by positive or negative zero is also DivisionByZero.

## Type Safety

Hindley-Milner type checking is mandatory in every front end; no flag
disables it. Non-exhaustive matches are type errors. A well-typed program
cannot reach most runtime errors; see MODULE_EVAL.md for the ones that
remain.

## REPL

The REPL uses an in-memory rustyline history only. It writes no history
file, so entered input is not persisted to disk.

## Running Untrusted Programs

- Apply OS memory and time limits, for example a systemd-run user scope
  with MemoryMax, or ulimit together with timeout.
- Pass --fuel N to bound the number of evaluation steps on either
  evaluator; without it a divergent program runs until stopped.
- Prefer the surface evaluator for deep non-tail recursion: it stops at
  depth 4000 with a clean error, while --core grows heap memory.
- Keep PARLANG_PATH away from directories holding sensitive files.
- Run from a controlled working directory inside a container or sandbox.

Example:

```bash
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 \
  timeout 10s target/release/parlang untrusted.par
```

## Known Gaps

- No default step limit (--fuel N is opt-in) and no time limit on either
  evaluator.
- No import sandbox, by design: absolute and .. import paths reach any
  file the user can read. Isolate untrusted programs with a container or
  sandbox instead.
- Integer overflow is reported as a TypeError variant on the surface
  path.
- No fuzz targets or benchmarks exist.
- --fuel counts different units on the two evaluators (tree-walking
  steps on the surface evaluator, CEK machine steps on --core), so a
  fuel value does not transfer exactly between them.
- The trace subcommand streams its steps, so memory stays bounded by one
  machine state. An untraced preflight run under the same --fuel comes
  first, so a failing trace prints nothing on stdout; --fuel bounds
  both runs.
- Ctrl+C at the REPL discards the current input but cannot interrupt a
  running evaluation; use --fuel to bound evaluation.
- Name demangling applies to error messages and dumps, not to program
  output.
- Nesting inside patterns, type annotations and block comments is not
  depth-limited.

## Reporting a Vulnerability

Open an issue or contact the maintainer through
https://github.com/vansweej/parlang. Include a minimal program, the
command used and the observed behaviour.

## See Also

- [MODULE_MODULES.md](MODULE_MODULES.md) - module loading and imports
- [MODULE_EVAL.md](MODULE_EVAL.md) - surface evaluator
- [MODULE_CORE_EVAL.md](MODULE_CORE_EVAL.md) - Core machine
- [CLI_AND_REPL.md](CLI_AND_REPL.md) - command-line flags and REPL
- [ERROR_HANDLING.md](ERROR_HANDLING.md) - error types
- [TEST_GUIDELINES.md](TEST_GUIDELINES.md) - testing conventions
