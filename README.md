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
ParLang v0.5.0 - A small ML-alike functional language
Type expressions to evaluate them. Press Ctrl+D to exit.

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
prints `Type:` and its type, then its value. Ctrl+C discards the input typed
so far; press Ctrl+D to leave, and the REPL prints `Goodbye!`.

### The Core REPL

Run `parlang --core` with no file to start the Core REPL. Input is elaborated
to Core, linted and run on the CEK machine. It does not print types:

```text
ParLang v0.5.0 - A small ML-alike functional language
Type expressions to evaluate them. Press Ctrl+D to exit.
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
| `--fuel N` | Stop evaluation (surface or `--core`, file or REPL) after N steps; unlimited by default |
| `trace FILE` | Show the Core reduction trace (`--fuel N`, `--raw`) |
| `kernel-check` | Check one function: `kernel-check FILE --fn NAME` |

The default fuel for `trace` is 10000. See
[docs/CLI_AND_REPL.md](docs/CLI_AND_REPL.md) for the full help text.

## Language Tour

This tour shows the core of the language. Each snippet is a program file or a
REPL input. A `-- prints:` comment gives the output of the program. For the
full reference, see [docs/LANGUAGE_SPEC.md](docs/LANGUAGE_SPEC.md).

### Comments

A line comment starts with `--` and runs to the end of the line. A block
comment is written `{- ... -}`, and block comments can be nested. ParLang has
no `#` comments.

```parlang
-- a line comment
{- a block comment {- with a nested one -} still inside -}
1 + 2
-- prints: 3
```

See [docs/LANGUAGE_SPEC.md](docs/LANGUAGE_SPEC.md) for the lexical rules.

### Values and Types

The base types are `Int` (64-bit, overflow-checked), `Float` (for example
`3.14`), `Bool`, `Char` (for example `'a'`) and unit `()`. A string literal is
a `List Char`, so you can use the list functions of the prelude on strings.
A program is a list of declarations, each ending in `;`, followed by an
optional final expression. The program prints the value of that expression.

```parlang
let n = 1 + 2 * 3;
let big = n > 5;
let c = 'a';
let u = ();
let s = "abc";
length s
-- prints: 3
```

See [docs/TYPE_SYSTEM.md](docs/TYPE_SYSTEM.md) and
[docs/STRINGS.md](docs/STRINGS.md).

### Let, Functions and Recursion

`let x = e;` binds a name at the top level. `let x = e in body` binds a name
locally. A lambda is written `fun x -> e`, and functions of more than one
argument are curried. You write recursion with `rec`: `rec f -> e` binds `f`
inside `e`.

```parlang
let double = fun x -> x * 2;
let add = fun a -> fun b -> a + b;
let fact = rec fact -> fun n ->
    if n == 0 then 1 else n * fact (n - 1);
let y = let z = add 1 2 in double z;
fact 5 + y
-- prints: 126
```

See [docs/LANGUAGE_SPEC.md](docs/LANGUAGE_SPEC.md) for the expression
grammar.

### Conditionals and Pattern Matching

`if c then a else b` needs a `Bool` condition and two branches of the same
type. `match e with | p -> e ...` tries the arms in order. Patterns can be
Int, Bool and Char literals, variables, wildcards `_`, constructors, tuples
and records. The
prelude type `Option` with `Some` and `None` is a common case.

```parlang
let safe_div = fun a -> fun b ->
    if b == 0 then None else Some (a / b);
let or_zero = fun o -> match o with
    | Some v -> v
    | None -> 0;
or_zero (safe_div 10 2) + or_zero (safe_div 1 0)
-- prints: 5
```

See [docs/SUM_TYPES.md](docs/SUM_TYPES.md) and
[docs/EXHAUSTIVENESS_CHECKING.md](docs/EXHAUSTIVENESS_CHECKING.md).

### Tuples and Records

A tuple such as `(42, true)` has positional projections `.0`, `.1` and so on.
A record such as `{x: 3, y: 4}` has named fields that you read with `p.x`.
Records are closed. Both can be taken apart with patterns. The checker must
already know a record type at the place where a field is read. So a bare
lambda parameter cannot be used as a record.

```parlang
let pair = (42, true);
let swap = fun p -> match p with | (a, b) -> (b, a);
let pt = {x: 3, y: 4};
let total = match pt with | {x: a, y: b} -> a + b;
pair.0 + total + (swap (1, 2)).0
-- prints: 51
```

See [docs/RECORDS.md](docs/RECORDS.md) for records and functions.

### Type Annotations and Aliases

Type inference needs no annotations, but you can add them to a `let` binding
(`let x : Int = 42;`) or to a lambda parameter (`fun (n : Int) -> ...`). A
declaration `type T = ...;` gives a name to a type. The name stands for the
type in annotations and other types, but an alias cannot be an instance head.

```parlang
type IntFn = Int -> Int;
let inc : IntFn = fun x -> x + 1;
let double = fun (n : Int) -> n * 2;
double (inc 20)
-- prints: 42
```

See [docs/TYPE_ANNOTATIONS.md](docs/TYPE_ANNOTATIONS.md).

### Data Types and Deriving

A `data` declaration introduces a sum type with named constructors, which may
take arguments and type parameters. A top-level `data` declaration can derive
`Eq`, `Ord` and `Show`. Constructors must be fully applied, so a bare `Some`
or `map Some xs` is rejected.

```parlang
-- Sum types with derived equality, ordering and show
data Shape = Circle Int | Rect Int Int | Empty deriving (Eq, Ord, Show);
data Tree a = Leaf | Node (Tree a) a (Tree a) deriving (Eq, Ord, Show);
let t = Node Leaf 2 (Node Leaf 3 Leaf);
if t == t then (if Rect 1 2 < Rect 1 3 then 1 else 0) else 0
-- prints: 1
```

See [docs/SUM_TYPES.md](docs/SUM_TYPES.md),
[docs/GENERIC_TYPES.md](docs/GENERIC_TYPES.md) and
[ADR 0019](docs/adr/0019-built-in-ord-show-and-deriving.md).

### The Implicit Prelude

Every program and both REPLs implicitly import the embedded `prelude.par`
(source: `crates/parlang/std/prelude.par`). It defines
`List a` (`Nil`, `Cons`), `Option a` (`None`, `Some`), the `Functor`,
`Applicative` and `Monad` classes with instances for both types, the
operators `>>=`, `<$>` and `<*>`, and helpers such as `append`, `foldr`,
`foldl`, `length`, `reverse`, `filter`, `head`, `tail` and `fromOption`.
An explicit `import "prelude.par" hiding (...)` replaces the implicit import.
The embedded standard library also holds `map.par`, a balanced finite map
that programs import explicitly (see [docs/MAP_LIBRARY.md](docs/MAP_LIBRARY.md)).
There is no `Either` type. See [docs/PRELUDE.md](docs/PRELUDE.md).

### Type Classes

The built-in classes `Eq`, `Ord` and `Show` provide `==`, `<`, `compare`
(returning `LT`, `EQ` or `GT`) and `show`; tuples and records get them
structurally. User classes declare method signatures and instances supply
the bodies; instances may carry constraints such as `Eq a => Eq (Box a)`.
Constructor classes (such as `Functor` over `Option`) and superclasses are
supported, and both evaluators use dictionary passing.

```parlang
-- A user-defined class with an instance for Bool
class Size a where { size : a -> Int };
instance Size Bool where { size = fun b -> if b then 1 else 0 };
size true + size false
-- prints: 1
```

See [docs/TYPE_SYSTEM.md](docs/TYPE_SYSTEM.md) and
[ADR 0014](docs/adr/0014-dictionary-passing.md).

### Do-Notation

A `do` block chains monadic steps: `x <- e` binds a result, `let x = e;`
binds a plain value, and the last expression is the block result. It works
for any `Monad` instance, including `Option` and `List`. A `do` block uses
the `bind` in scope, by default the prelude's `Monad` method.

```parlang
-- Short-circuiting division in the Option monad
let safeDiv = fun a -> fun b -> if b == 0 then None else Some (a / b);
let calc = fun n -> do { q <- safeDiv 100 n; let r = q + 1; pure (r * 2) };
fromOption 0 (calc 5)
-- prints: 42
```

See [docs/LANGUAGE_SPEC.md](docs/LANGUAGE_SPEC.md).

### Operators and Fixity

Operators are ordinary bindings written in parentheses, and top-level
`infixl`, `infixr` and `infix` declarations set their precedence and
associativity. Sections such as `(+ 1)` partially apply an operator, and
backticks turn a named function into an infix operator.

```parlang
-- User operators, sections and backtick application
infixl 1 |>;
infixl 6 `minus`;
let (|>) = fun x -> fun f -> f x;
let minus = fun a -> fun b -> a - b;
(3 |> (+ 1) |> (* 10)) + (10 `minus` 2 * 3)
-- prints: 44
```

See [docs/LANGUAGE_SPEC.md](docs/LANGUAGE_SPEC.md).

### Modules and Imports

Imports are top-level declarations; each form ends in a semicolon:

```parlang
import "stdlib.par";
import "stdlib.par" (double, compose);
import "stdlib.par" hiding (abs);
import "stdlib.par" as T;
import qualified "stdlib.par" as S;
-- qualified names are then written S.double
```

A file may begin with an export header `module (f, (++), T(..), C);`;
without one, all of its own top-level declarations are exported, while
imports are not re-exported unless listed. Instances always travel and
fixities travel with exported operators. Paths are resolved against the
importing file's directory, then each `PARLANG_PATH` entry, then the
embedded standard library; each file is loaded once and import cycles
are errors. See [docs/MODULE_MODULES.md](docs/MODULE_MODULES.md) and
[ADR 0018](docs/adr/0018-typed-modules-and-prelude.md).

### Program Output

Running a file prints the `show` text of its final expression. Strings print
in double quotes and characters in single quotes, so `"hi"` prints as `"hi"`
and `Some 1` prints as `Some 1`. A program whose result is a function is
rejected with a type error, because functions have no `Show` instance.
See [docs/TYPE_SYSTEM.md](docs/TYPE_SYSTEM.md).

### Exhaustiveness Checking

Pattern matches are checked for exhaustiveness at type-check time. A match
that misses a case is a type error naming a missing pattern, and the
program does not run. Redundant arms are not reported.

```parlang
-- Rejected: Non-exhaustive match: missing Some None
let f = fun o -> match o with
| Some (Some n) -> n
| None -> 0
in f None
```

See [docs/EXHAUSTIVENESS_CHECKING.md](docs/EXHAUSTIVENESS_CHECKING.md).

## Examples

Run any example with `cargo run -- crates/parlang/examples/<file>.par`, or
with `parlang <file>` once the binary is installed.

| File | Shows |
|------|-------|
| `simple.par` | A minimal program |
| `comments.par` | Line and nested block comments |
| `conditional.par` | `if` expressions |
| `math.par` | Integer arithmetic |
| `currying.par` | Curried functions and partial application |
| `factorial.par` | A recursive factorial |
| `recursion.par` | Recursive functions |
| `tuples.par` | Tuples and tuple patterns |
| `pattern_matching.par` | `match` expressions and patterns |
| `exhaustiveness.par` | A complete match on Option |
| `sum_types.par` | User-defined sum types |
| `generic_types.par` | Polymorphic data types |
| `generic_list.par` | A polymorphic list type |
| `generic_tree.par` | A polymorphic tree type |
| `generic_result.par` | A polymorphic result type |
| `hkt.par` | Higher-kinded type parameters |
| `type_annotations.par` | Type annotations |
| `type_aliases.par` | Type aliases |
| `type_alias_simple.par` | A simple type alias |
| `type_alias_nested.par` | Two function type aliases |
| `type_alias_binary.par` | A type alias with two parameters |
| `recursive_type_check.par` | Type checking recursive definitions |
| `records.par` | Records: fields, patterns, records in constructors |
| `string.par` | A library of string functions over List Char |
| `use_strings.par` | Working with strings |
| `operators.par` | Fixity, user operators, sections, backtick infix |
| `classes.par` | Type classes and instances |
| `deriving.par` | Deriving `Eq`, `Ord` and `Show` |
| `ord.par` | Superclasses: Leq and Top classes with Box instances |
| `monad.par` | Functor and Monad over Option and List |
| `monad_from_scratch.par` | Hides the prelude classes and rebuilds them by hand |
| `do_notation.par` | Do-notation over Option and List |
| `qualified.par` | Qualified imports and `S.name` references |
| `stdlib.par` | Small Int helpers imported by other examples |
| `use_stdlib.par` | Importing a library module |
| `use_recursion.par` | Importing recursive definitions |
| `mvp.par` | A tree sort of a string's characters |
| `stdlib/map.par` | A map library module |
| `stdlib/treemap.par` | A tree-based map library module |
| `use_map.par` | Importing the embedded std `map.par` balanced map |

Outputs pinned by the example tests for some examples:

| File | Output |
|------|--------|
| `operators.par` | `256644` |
| `deriving.par` | `111111` |
| `classes.par` | `10111` |
| `do_notation.par` | `42790` |
| `monad.par` | `337452` |
| `ord.par` | `11197` |
| `mvp.par` | `"aglnpr"` |
| `records.par` | `{dist: 7, first: 4, label: "ada", packed: 43, size: 39}` |
| `use_map.par` | `90948` |

The test `every_example_typechecks_and_runs` in
`crates/parlang/tests/examples_execution_tests.rs` type checks and runs every
example.

## Documentation

The full index is [docs/README.md](docs/README.md).

Language reference:

- [LANGUAGE_SPEC](docs/LANGUAGE_SPEC.md): the language specification
- [TYPE_SYSTEM](docs/TYPE_SYSTEM.md): the type system
- [TYPE_INFERENCE](docs/TYPE_INFERENCE.md): Hindley-Milner type inference
- [TYPE_ANNOTATIONS](docs/TYPE_ANNOTATIONS.md): type annotations
- [GENERIC_TYPES](docs/GENERIC_TYPES.md): polymorphic data types
- [SUM_TYPES](docs/SUM_TYPES.md): sum types and constructors
- [RECORDS](docs/RECORDS.md): closed records
- [STRINGS](docs/STRINGS.md): characters and strings
- [EXHAUSTIVENESS_CHECKING](docs/EXHAUSTIVENESS_CHECKING.md): match
  exhaustiveness checking
- [ERROR_HANDLING](docs/ERROR_HANDLING.md): parse, module, type, evaluation
  and Core errors and their prefixes

Standard library:

- [PRELUDE](docs/PRELUDE.md): the implicit prelude
- [MAP_LIBRARY](docs/MAP_LIBRARY.md): the map library

Tools:

- [CLI_AND_REPL](docs/CLI_AND_REPL.md): command-line options and the REPL
- [EDITOR_SUPPORT](docs/EDITOR_SUPPORT.md): editor integration

From surface to Core:

- [CORE_OPERATIONAL_SEMANTICS](docs/CORE_OPERATIONAL_SEMANTICS.md):
  operational semantics of the Core IR
- [MODULE_ELABORATE](docs/MODULE_ELABORATE.md): elaboration of the typed AST
  to Core
- [MODULE_CORE_LINT](docs/MODULE_CORE_LINT.md): the Core type checker (lint)
- [MODULE_CORE_EVAL](docs/MODULE_CORE_EVAL.md): Core evaluation
- [MODULE_CORE_PRELUDE](docs/MODULE_CORE_PRELUDE.md): the small Core seed
  environment used by tests
- [KERNEL_ELIGIBILITY](docs/KERNEL_ELIGIBILITY.md): the kernel-check analysis
  (could a function later run as a GPU kernel)

Inside the interpreter:

- [SYNTAX_TREE](docs/SYNTAX_TREE.md): the surface syntax tree
- [PARSER_GUIDE](docs/PARSER_GUIDE.md): the parser
- [MODULE_TYPES](docs/MODULE_TYPES.md): type representations, type schemes
  and class constraints
- [MODULE_TYPECHECKER](docs/MODULE_TYPECHECKER.md): inference, classes and
  instances, dictionaries, deriving, exhaustiveness and type errors
- [MODULE_DOT](docs/MODULE_DOT.md): Graphviz output for parsed, typed and
  Core programs
- [MODULE_MODULES](docs/MODULE_MODULES.md): the module system and imports
- [MODULE_EVAL](docs/MODULE_EVAL.md): the tree-walking evaluator

Project:

- [ARCHITECTURE](docs/ARCHITECTURE.md): how the components fit together
- [API_REFERENCE](docs/API_REFERENCE.md): the library API
- [EXAMPLES](docs/EXAMPLES.md): a guide to the example programs
- [SECURITY](docs/SECURITY.md): security considerations
- [TEST_GUIDELINES](docs/TEST_GUIDELINES.md): how tests are written
- [docs/adr/](docs/adr/): Architecture Decision Records 0001-0019, including
  0018 (typed modules and prelude) and 0019 (built-in Ord/Show and deriving)
- [book/README.md](book/README.md): the PDF/EPUB book, built with
  `nix build .#parlang-book`
- [CONTRIBUTING.md](CONTRIBUTING.md): contribution guidelines
- [CHANGELOG.md](CHANGELOG.md): release notes and changes per version

## Architecture

The workspace has three crates. `crates/parlang` holds the surface language:
parser, type checker, tree-walking evaluator, and the CLI and REPL.
`crates/parlang-core` holds the Core IR, its lint and the CEK machine.
`crates/parlang-driver` holds the runner binary.

```text
source
  -> parse            parser.rs, fixity.rs
  -> link imports     modules.rs, modules/ (plus the implicit prelude)
  -> type check       typechecker.rs, derive.rs, match_coverage.rs
  -> dictionaries     dictionary.rs (erased again before eval.rs)
  -> evaluate         eval.rs (tree-walking evaluator)
     or elaborate     elaborate.rs (to Core)
        -> lint       parlang-core lint.rs
        -> run        parlang-core machine.rs (CEK machine)
  -> output           output.rs (show text of the result)
```

The CEK machine is the only Core evaluator. See
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md),
[docs/MODULE_MODULES.md](docs/MODULE_MODULES.md) and
[docs/MODULE_ELABORATE.md](docs/MODULE_ELABORATE.md).

## Development

### Building and Testing

Run every tool in the Nix dev shell: `nix develop . --command <cmd>`. Run
builds and tests inside a memory-contained scope:

```bash
systemd-run --user --scope -p MemoryAccounting=1 -p MemoryMax=70% \
  -p MemorySwapMax=0 env CARGO_TARGET_DIR=/tmp/parlang-cargo \
  nix develop . --command cargo test --workspace
```

Always pass `--workspace`. `default-members` covers only `crates/parlang`.
Tests in `crates/parlang/src/main.rs` read README.md and
docs/CLI_AND_REPL.md for banners and help text, so keep both in sync with
the CLI.

### Linting and Formatting

```bash
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt
```

Clippy runs with pedantic warnings. Before a PR, run clippy, then fmt, then
the tests.

### Code Coverage

Coverage floor: at least 90% line coverage for the workspace and for each crate
(`parlang`, `parlang-core`, `parlang-driver`), measured by `scripts/coverage.sh`
with cargo-llvm-cov, counting `crates/*/src` only, with no source-file exclusions.
Note: in-file `#[cfg(test)]` modules under `src/` are counted (cargo-llvm-cov has no stable per-function exclusion).

Run the script through the same wrapper, with a separate target directory and
`RUST_MIN_STACK=67108864`:

```bash
systemd-run --user --scope -p MemoryAccounting=1 -p MemoryMax=70% -p MemorySwapMax=0 env CARGO_TARGET_DIR=/tmp/parlang-llvmcov RUST_MIN_STACK=67108864 nix develop . --command bash scripts/coverage.sh
```

The script writes `lcov.info` and an HTML report (`html/index.html`) to
`/tmp/parlang-coverage-llvmcov` (override with `COVERAGE_OUT`). It prints
per-file, per-crate and workspace percentages, and exits 1 when the workspace
or any crate is below `COVERAGE_MIN` (default 90).

Instrumentation enlarges stack frames, so deep parses and evaluations can
overflow the default test-thread stack; the variable gives each test thread
64 MiB. `RUST_MIN_STACK` only sizes threads spawned without an explicit
size, such as libtest's test threads; the evaluator thread always gets
`EVALUATOR_STACK_SIZE` (256 MiB). `scripts/coverage.sh` sets the
variable to 67108864 when it is unset.

See [CONTRIBUTING.md](CONTRIBUTING.md) and
[docs/TEST_GUIDELINES.md](docs/TEST_GUIDELINES.md).

## License

ParLang is released under the [MIT License](LICENSE).
