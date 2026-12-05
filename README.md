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

## License

ParLang is released under the [MIT License](LICENSE).
