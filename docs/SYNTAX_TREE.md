# Syntax Tree Guide

This chapter describes the surface syntax tree of ParLang. That is the data
structure the parser builds and every later stage reads. All of the types
live in `crates/parlang/src/ast.rs`.

- `crates/parlang/src/parser.rs` builds the tree (`parse_expr()`,
  `parse_program()`).
- The module linker in `crates/parlang/src/modules/` loads imported files,
  renames their names and flattens them into a single `Program`.
- `crates/parlang/src/typechecker.rs` infers types. The typed variant of the
  tree, produced by `typecheck_typed` and related functions, lives in
  `crates/parlang/src/typed_ast.rs`.
- `crates/parlang/src/eval.rs` (the tree-walking evaluator) consumes the
  tree; `crates/parlang/src/elaborate.rs` lowers the typed tree to Core IR.

Note: the `///` doc comment near the top of `ast.rs` is older than this
guide. It still mentions `Lit`, `RecordAccess` and `SumType`, none of which exist any
more. Trust the type definitions over that comment.

## Overview

```mermaid
flowchart LR
    A["source text"] --> B["parser.rs: Program"]
    B --> C["modules/: linked Program"]
    C --> D["typechecker.rs: typed_ast.rs"]
    D --> E["elaborate.rs: Core IR"]
    C --> F["eval.rs: Value"]
```

The tree has six main type families:

| Type | Role |
|------|------|
| `Program` | A whole file: declarations plus an optional body |
| `Decl` | One top-level declaration |
| `Expr` | An expression |
| `Pattern`, `Literal` | Match patterns and the literals they can contain |
| `TypeAnnotation`, `TypeExpr` | Written types |
| `ImportDecl` and friends | Module headers and import lines |

## Programs

`Program` (`crates/parlang/src/ast.rs`, `Program`) has three fields:

| Field | Meaning |
|-------|---------|
| `decls` | Top-level declarations, in source order |
| `body` | Optional final expression; `None` for a pure library file |
| `strings` | A `StringNames` value (see below) |

Later stages read `Program` directly. It is never lowered into a nested
`Expr`.

`StringNames` holds two fields, `cons` and `nil`, which default to `"Cons"`
and `"Nil"`. They name the constructors that string literals desugar to after
module linking. The linker may rename the prelude's `List` constructors, and
this record tells later stages what the new names are.

## Declarations

`Decl` (`crates/parlang/src/ast.rs`, `Decl`) has eight variants. The `doc`
field on several variants is reserved and is always `None` for now.

| Variant | Fields | Surface form |
|---------|--------|--------------|
| `Let` | `name`, `ty_ann`, `value`, `doc` | top-level `let` binding |
| `Data` | `name`, `type_params`, `constructors`, `deriving`, `doc` | `data T a = ...;` |
| `TypeAlias` | `name`, `ty_expr`, `doc` | top-level `type X = T;` |
| `Class` | `name`, `param`, `superclasses`, `methods`, `doc` | `class C a where { ... };` |
| `Instance` | `class`, `context`, `head`, `methods`, `doc` | `instance ...` |
| `Fixity` | `assoc`, `prec` (a `u8`), `ops` | `infixl 6 <+>;` |
| `Module` | `exports` | `module (...);` header |
| `Import` | an `ImportDecl` | `import "...";` |

Notes:

- `Data.deriving` is a list of class names. Both the parenthesised and the
  single-name forms are accepted:

```parlang
data T a = A | B a (T a) deriving (Eq, Ord, Show);
data C = R | G deriving Eq;
```

- In `Class.methods`, each method is a name paired with a
  `TypeAnnotation`. In `Instance.methods`, each method is a name paired
  with an `Expr`. `Instance.head` is a `TypeAnnotation`.

```parlang
class Functor f where { map : (a -> b) -> f a -> f b };
```

- `Fixity.assoc` is an `Assoc` (`Left`, `Right` or `NonAssoc`). `Assoc` is
  defined in `crates/parlang/src/fixity.rs` and reused here.

## Modules and Imports

A module header lists exports, and each import line becomes one
`ImportDecl`:

```parlang
module (double, (>>=), Tree(..), Shape, Eq(eq, (<+>)), module L);
import "lib.par";
import "p" (f, T(..), (<+>));
import "p" hiding (map);
import "p" as M;
import qualified "std/list.par" as L (C(A, B));
import "p" ();
```

`ImportDecl` (`crates/parlang/src/ast.rs`, `ImportDecl`) is a struct:

| Field | Meaning |
|-------|---------|
| `path` | The quoted file path |
| `qualified` | `true` for `import qualified` |
| `alias` | `Some("M")` for `as M`, otherwise `None` |
| `items` | An `ImportList` |

`ImportList`:

| Variant | Surface form | Note |
|---------|--------------|------|
| `All` | `import "p";` | everything exported |
| `Only` | `import "p" (f, T(..));` | an empty list `()` imports only instances |
| `Hiding` | `import "p" hiding (map);` | everything except the listed names |

`ImportItem`:

| Variant | Surface form | Note |
|---------|--------------|------|
| `Value` | `f`, `(<+>)` | operators are stored without parentheses, e.g. `<+>` |
| `Entity` | `T`, `T(..)`, `C(A, B)` | fields `name` and `members` |

A bare uppercase item never names a constructor. It names a type or a class.

`Members` (the part after an `Entity` name):

| Variant | Surface form |
|---------|--------------|
| `NameOnly` | `T` or `T()` |
| `All` | `T(..)` |
| `Listed` | `T(A, B)`; operators are stored without parentheses |

`ExportItem`:

| Variant | Surface form | Note |
|---------|--------------|------|
| `Item` | any `ImportItem` | wraps an `ImportItem` |
| `Module` | `module L` | re-exports everything imported under alias `L` |

## Expressions

`Expr` (`crates/parlang/src/ast.rs`, `Expr`) has 19 variants:

| Variant | Contents | Surface example |
|---------|----------|-----------------|
| `Int` | `i64` | `42` |
| `Bool` | `bool` | `true` |
| `Char` | `char` | `'a'` |
| `Float` | `f64` | `1.5` |
| `Var` | name | `x`, `M.f` |
| `BinOp` | `BinOp`, left, right | `1 + 2` |
| `If` | condition, then, else | `if c then a else b` |
| `Let` | name, optional `TypeAnnotation`, value, body | `let x = 1 in x` |
| `Fun` | parameter, optional `TypeAnnotation`, body | `fun n -> n` |
| `App` | function, argument | `f x` |
| `Rec` | name, body | `rec f -> fun n -> ...` |
| `Match` | scrutinee, list of (`Pattern`, `Expr`) arms | `match e with ...` |
| `Tuple` | element list | `(10, 20)`, `()` |
| `TupleProj` | tuple, index | `(10, 20).0` |
| `TypeAlias` | name, `TypeExpr`, body | `type MyInt = Int in 42` |
| `Record` | list of (field, `Expr`) | `{ x: 10, y: 20 }` |
| `FieldAccess` | record, field name | `person.name` |
| `TypeDef` | `name`, `type_params`, `constructors`, `body` | `data Color = Red \| Green in Red` |
| `Constructor` expression | name, argument list | `Red`, `Some 1` |

`TypeDef` is the expression-level form `data ... in body`. The top-level
`data ...;` form is `Decl::Data`.

## Desugared Forms

Some surface syntax has no variant of its own. The parser rewrites it into
the variants above:

| Surface | Tree |
|---------|------|
| `"ab"` | `Constructor("Cons", [Char 'a', ...])`, ending in `Constructor("Nil", [])` |
| `()` | `Tuple([])` |
| `(+ 1)` (section) | `Fun("$sec", ...)` |
| `(+)` (built-in operator) | `Fun "$lhs" (Fun "$rhs" (BinOp ...))` |
| `a <+> b` (user operator) | `App(App(Var "<+>", a), b)` |
| `do { x <- m; pure x }` | `App(App(Var "bind", m), Fun(x, ...))` |
| `M.f`, `M.Nil` | `Var("M.f")`, `Constructor("M.Nil", ...)` |
| `M .f` (with a space) | `FieldAccess` on `Constructor M` |

More detail:

- There is no string variant. String literals desugar at parse time, and
  after linking the constructor names come from `Program.strings`.
- There is no list literal syntax.
- Inside a `do` block, a `let` statement becomes `Expr::Let`, and a bare
  statement binds `_`.
- Qualified names are plain dotted strings. The same holds for types: a
  qualified type annotation becomes `Concrete("M.U")`.

## Patterns

`Pattern` (`crates/parlang/src/ast.rs`, `Pattern`):

| Variant | Surface | Note |
|---------|---------|------|
| `Literal` | `0`, `true`, `'a'` | holds a `Literal` |
| `Var` | `n` | binds the value |
| `Wildcard` | `_` | matches anything |
| `Tuple` | `(a, b)` | |
| `Record` | `{ name: n }` | may list only some of the fields |
| `Constructor` | `B x rest` | name plus argument patterns |

`Literal` has only `Int` (`i64`), `Bool` and `Char`. It is used only in
patterns, so there are no float literal patterns.

```parlang
-- a record pattern that names only one field
match person with
| { name: n } -> n
```

Match exhaustiveness is checked at type-check time by
`crates/parlang/src/match_coverage.rs`.

## Type Syntax

There are two type languages.

`TypeAnnotation` is used for annotations on `let` and `fun`, class method
signatures and instance heads:

| Variant | Meaning |
|---------|---------|
| `Concrete` | named type starting with an uppercase letter, e.g. `Int`, `M.U` |
| `Var` | type variable starting with a lowercase letter |
| `Fun` | function type `a -> b` |
| `App` | type constructor applied to arguments, e.g. `Tree a` |
| `VarApp` | type variable applied to arguments (higher-kinded), e.g. `f a` |

`TypeExpr` is used only by type aliases (`Expr::TypeAlias` and
`Decl::TypeAlias`). Its variants are `Int`, `Bool`, `Fun` and `Alias` (a
reference to another alias by name).

## Operators

`BinOp` covers the built-in operators:

| Variant | Symbol |
|---------|--------|
| `Add` `Sub` `Mul` `Div` | `+` `-` `*` `/` |
| `Eq` `Neq` | `==` `!=` |
| `Lt` `Le` `Gt` `Ge` | `<` `<=` `>` `>=` |

User-defined operators are not `BinOp`s. They are ordinary applications of
a `Var` (see Desugared Forms). Fixities are resolved while parsing by
`crates/parlang/src/fixity.rs`.

## Printing the Tree

`ast.rs` implements `Display` for `Expr`, `Program`, `TypeExpr`,
`TypeAnnotation`, `Literal`, `Pattern` and `BinOp`:

- `Expr` fully parenthesises compound forms, so `1 + 2` prints as
  `(1 + 2)`.
- `Program` prints just the body when there are no declarations, and
  otherwise prints `(d1; d2; body)`.

The public helpers `fixity_decl_text` (for example `infixl 6 <+>`, with
identifier operators written in backticks), `module_decl_text` (the
`module (...)` header) and `import_decl_text` (one import line) render
declarations. Private helpers such as `value_name_text` and
`import_item_text` support them.

Print a file's tree with `parlang f.par --dump`. Use `--dump --stage typed`
to print the typed tree (rendered by `typed_program_to_text`) and
`--dump-dot` for Graphviz output (`crates/parlang/src/dot.rs`).

## Changing the Tree

Adding or changing an `Expr` or `Decl` variant touches every module that
matches on it. Check these files in `crates/parlang/src/`:

- `ast.rs` - the type itself and its `Display` impl
- `parser.rs` - construction and parser tests
- `typechecker.rs` - inference; if the typed form changes, also
  `typed_ast.rs` and `elaborate.rs`
- `eval.rs` - evaluation
- `dot.rs` - Graphviz output for both the parsed and the typed tree
- `modules/link.rs`, `modules/rename.rs`, `modules/interface.rs` - linking
- `dictionary/` (`erase.rs`, `show.rs`) - rebuild expressions from the typed
  tree
- `derive.rs` - builds derived instances
- `match_coverage.rs` - pattern changes

Grep for the variant (for example `Expr::TypeDef`) to confirm the list.
Then run `cargo test --workspace` to catch any exhaustive matches that were
missed.

## See Also

- [PARSER_GUIDE.md](PARSER_GUIDE.md) - how source text becomes this tree
- [CLI_AND_REPL.md](CLI_AND_REPL.md) - `--dump` and `--dump-dot` flags
- [MODULE_MODULES.md](MODULE_MODULES.md) - module linking and renaming
- [MODULE_TYPECHECKER.md](MODULE_TYPECHECKER.md) - type inference
- [MODULE_ELABORATE.md](MODULE_ELABORATE.md) - lowering to Core IR
- [MODULE_DOT.md](MODULE_DOT.md) - Graphviz rendering of the tree
- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md) - the language reference
