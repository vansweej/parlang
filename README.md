# ParLang

ParLang is a small ML-alike functional language with an interpreter written
in Rust. Every program is type checked with Hindley-Milner inference before
it runs. Programs run either on a tree-walking evaluator or, after
elaboration to a typed Core IR, on a CEK machine. The Cargo workspace has
three crates: `parlang` (the surface language and CLI), `parlang-core` (the
Core IR) and `parlang-driver` (a runner binary).

## Features

- Hindley-Milner type inference, which runs before every evaluation
- Module imports (plain, qualified, selective, hiding) and an implicit prelude
- Built-in `Eq`, `Ord` and `Show` classes, with `deriving (Eq, Ord, Show)`
- Structural equality, ordering and display for tuples and records
- Type classes, including constructor classes and superclasses
- Do-notation for any `Monad` instance
- User-defined operators with fixity declarations and operator sections
- Static exhaustiveness checking: a non-exhaustive match is a type error
- Records, tuples, sum types, type aliases and type annotations
- Two evaluators: a tree-walker, and a Core CEK machine reached through
  elaboration and a Core lint pass
- A surface REPL and a Core REPL
- Dumps of the parsed, typed and Core stages as text or Graphviz DOT
- A Core reduction trace and a kernel check for single functions
- A Nix flake that builds the interpreter and the book

## Installation

ParLang builds with Cargo inside the Nix development shell, which pins the
Rust toolchain:

```bash
nix develop . --command cargo build --release
```

To build the package with Nix instead (the binary is `parlang`):

```bash
nix build
./result/bin/parlang
```

## Usage

### Running a File

A program is a sequence of top-level declarations, each ending in `;`,
followed by an optional final expression. ParLang prints the value of that
expression. Save this as `sum.par`:

```parlang
-- the value of the final expression is printed
1 + 2 + 3
```

Run it on the surface evaluator:

```bash
parlang sum.par
```

It prints:

```text
6
```

### The REPL

Run `parlang` with no file to start the surface REPL:

```text
ParLang v0.2.0 - A small ML-alike functional language
Type expressions to evaluate them. Press Ctrl+C to exit.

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

The prompt is `> ` and continuation lines show `... `. Each expression
prints `Type:` and its type, then its value. Despite the banner, Ctrl+C does
not exit; press Ctrl+D to leave, and the REPL prints `Goodbye!`.

### The Core REPL

Run `parlang --core` with no file to start the Core REPL. Input is elaborated
to Core, linted and run on the CEK machine. It does not print types:

```text
ParLang v0.2.0 - A small ML-alike functional language
Type expressions to evaluate them. Press Ctrl+C to exit.
Evaluating on the Core CEK machine (--core).

> 1 + 2
3
```

### Command-Line Reference

| Command | Effect |
|---------|--------|
| `parlang FILE` | Run a file on the surface evaluator |
| `parlang` | Start the surface REPL (also `parlang repl`) |
| `--core FILE` | Run a file on the Core CEK machine |
| `--core` | Start the Core REPL |
| `--dump` | Print a stage of FILE as indented text |
| `--dump-dot` | Print a stage of FILE as Graphviz DOT |
| `--stage S` | Stage to dump (default `parsed`): `parsed`, `typed`, `core` or `lint` |
| `trace FILE` | Show the Core reduction trace (`--fuel N`, `--raw`) |
| `kernel-check` | Check one function: `kernel-check FILE --fn NAME` |

The default fuel for `trace` is 10000. See
[docs/CLI_AND_REPL.md](docs/CLI_AND_REPL.md) for the full help text.

## License

ParLang is released under the [MIT License](LICENSE).
