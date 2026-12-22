# ParLang Examples Guide

This guide walks through the example programs in crates/parlang/examples/.
Each file is a complete ParLang program. The test suite runs every one.

How the tests check the examples: the integration test file
crates/parlang/tests/examples_execution_tests.rs typechecks and runs every
example. It also checks that the typed AST is consistent, that the typed dump
renders, that the dictionary translation agrees, and that the surface
evaluator and the Core evaluator give the same result. Imports resolve
against the examples directory.

A program is a list of top-level declarations, each ending in ';', followed
by an optional final expression. The CLI prints the show text of that final
expression. Strings print in double quotes and Chars in single quotes.

In the tables below, the Output column shows the printed value only where a
test pins it. A '-' means no test pins the output, so this guide does not
state it. A parlang listing whose last line is a '-- prints: V' comment is a
complete program: the test `every_doc_prints_claim_holds_on_both_evaluators`
in crates/parlang/tests/examples_execution_tests.rs runs every such listing
in README.md and docs/*.md on both evaluators and checks that it prints V.
Listings without such a comment are short excerpts and can be partial.

## Running the Examples

```bash
cargo run -- crates/parlang/examples/simple.par
cargo run -- crates/parlang/examples/simple.par --core
cargo run -- trace crates/parlang/examples/simple.par --fuel 10000
cargo run -- kernel-check crates/parlang/examples/factorial.par --fn factorial
```

The first command runs a file on the tree-walking evaluator. The --core flag
runs the elaborated Core term on the Core CEK machine instead. The trace
subcommand prints Core reduction steps. The kernel-check subcommand checks
one named function against the kernel rules.

## Basics

| File | Shows | Output |
|------|-------|--------|
| simple.par | let-bound functions and application | 20 |
| comments.par | line and nested block comments | - |
| conditional.par | if-then-else | - |
| math.par | top-level declarations ending in ';' | - |
| currying.par | curried functions and partial application | - |
| factorial.par | recursion with rec | - |
| recursion.par | recursive functions | - |
| pattern_matching.par | match expressions | - |
| tuples.par | tuples | - |
| `recursive_type_check.par` | type inference for recursive functions | - |

```parlang
let double = fun x -> x + x
in let quadruple = fun x -> double (double x)
in quadruple 5
-- prints: 20
```

Comments use two dashes for a line comment and braces with dashes for a
block comment. Block comments nest:

```parlang
{- Block comments can span multiple lines
   and {- nest -} inside each other. -}

42 {- inline comment -} -- trailing comment
```

factorial.par defines a recursive function with rec. The kernel-check
subcommand rejects it as R3 recursion, which makes it a handy example of a
kernel-check failure.

## Types and Data

| File | Shows | Output |
|------|-------|--------|
| type_annotations.par | explicit type annotations | - |
| type_aliases.par | an Int alias | - |
| type_alias_simple.par | a simple alias | - |
| type_alias_binary.par | an alias for a two-argument function type | - |
| type_alias_nested.par | two function type aliases | - |
| generic_types.par | matching on a parameterised Option | - |
| generic_list.par | a parameterised list type | - |
| generic_tree.par | a parameterised tree type | - |
| generic_result.par | a parameterised result type | - |
| sum_types.par | data declarations and match | - |
| exhaustiveness.par | an exhaustive match on Option | - |
| records.par | closed records and record patterns | see below |
| hkt.par | a type parameter of higher kind | Some 1 |

records.par prints {dist: 7, first: 4, label: "ada", packed: 43, size: 39}.

```parlang
let swap = fun p -> match asPoint p with
  | { x: a, y: b } -> { x: b, y: a }
in
let getX = fun p -> match asPoint p with
  | { x: a } -> a
in
```

```parlang
data Wrap f a = MkWrap (f a);
let unwrap = fun w -> match w with | MkWrap x -> x;
let w1 = MkWrap (Some 1);
let w2 = MkWrap (Cons 1 Nil);
unwrap w1
-- prints: Some 1
```

## Strings

| File | Shows | Output |
|------|-------|--------|
| string.par | string helper functions | - |
| use_strings.par | importing and using string.par | - |
| mvp.par | a larger string-processing program | "aglnpr" |

Strings are List Char from the implicit prelude, so string helpers are
ordinary list functions:

```parlang
import "string.par";

let s1 = "Hello" in
let s2 = "World" in
let greeting = strcat (strcat s1 ", ") (strcat s2 "!") in
```

## Modules and Imports

| File | Shows | Output |
|------|-------|--------|
| stdlib.par | a module of small helpers | 0 |
| use_stdlib.par | a plain import | 30 |
| qualified.par | qualified and selective imports | 42 |
| use_recursion.par | importing recursive definitions | - |

```parlang
import "stdlib.par";
let result = compose double triple 5
in result
-- prints: 30
```

```parlang
import qualified "stdlib.par" as S;
import "stdlib.par" as T (compose);
let answer = T.compose S.double S.triple 7;
S.max answer (compose S.abs S.triple (0 - 1))
-- prints: 42
```

## Type Classes

| File | Shows | Output |
|------|-------|--------|
| classes.par | classes and a constrained instance | 10111 |
| ord.par | superclasses (Leq and Top) | 11197 |
| deriving.par | deriving Eq, Ord and Show | 111111 |
| monad.par | the prelude Monad class | 337452 |
| do_notation.par | do blocks over Option and List | 42790 |
| `monad_from_scratch.par` | rebuilding Functor, Applicative and Monad | see below |

`monad_from_scratch.par` prints 1123027309.

```parlang
data Shape = Circle Int | Rect Int Int | Empty deriving (Eq, Ord, Show);
data Tree a = Leaf | Node (Tree a) a (Tree a) deriving (Eq, Ord, Show);
```

```parlang
let safeDiv = fun a -> fun b -> if b == 0 then None else Some (a / b);
let calc = fun n -> do { q <- safeDiv 100 n; let r = q + 1; pure (r * 2) };
```

`monad_from_scratch.par` imports prelude.par while hiding the prelude classes,
then builds Functor, Applicative and Monad itself plus a Logged monad.

## Operators

| File | Shows | Output |
|------|-------|--------|
| operators.par | fixity declarations, sections, backtick infix | see below |

operators.par prints 256644.

```parlang
infixl 1 |>;
infixr 5 ++;
infixl 6 `minus`;
let (++) = append;
let (|>) = fun x -> fun f -> f x;
let minus = fun a -> fun b -> a - b;
```

## Larger Programs

| File | Shows | Output |
|------|-------|--------|
| mvp.par | a multi-part program over strings | "aglnpr" |
| stdlib/map.par | an association-list map demo | 146 |
| stdlib/treemap.par | a tree map demo | 400 |
| use_map.par | the std map.par module | 90948 |

The map programs are demo programs ending in one let-in chain, not importable libraries.
stdlib/map.par declares data Map k v = List (Tuple k v), so its constructor
is named List. See docs/MAP_LIBRARY.md for details. For an importable,
balanced map, use_map.par imports the standard map.par module.

## Older Expression Forms

Some older examples use expression forms such as data ... in, type ... in
and long let ... in chains. These forms are still accepted. New programs
usually use top-level declarations ending in ';':

```parlang
data List a = Nil | Cons a (List a) in
let myList = Cons 1 (Cons 2 (Cons 3 Nil)) in
```

## Writing a New Example

Put the new file in crates/parlang/examples/. The test
`every_example_typechecks_and_runs` picks it up automatically, as does the
surface and Core agreement test. To pin its output, add an expectation in
crates/parlang/tests/examples_execution_tests.rs.

## See Also

- README.md: the language tour
- docs/LANGUAGE_SPEC.md: the language specification
- docs/PRELUDE.md: the implicit prelude
- docs/MODULE_MODULES.md: the module system
- docs/CLI_AND_REPL.md: command-line and REPL usage
- docs/TEST_GUIDELINES.md: how tests are organised
