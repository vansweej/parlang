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

## See Also

- [PARSER_GUIDE.md](PARSER_GUIDE.md) - how source text becomes this tree
- [CLI_AND_REPL.md](CLI_AND_REPL.md) - `--dump` and `--dump-dot` flags
- [MODULE_MODULES.md](MODULE_MODULES.md) - module linking and renaming
- [MODULE_TYPECHECKER.md](MODULE_TYPECHECKER.md) - type inference
- [MODULE_ELABORATE.md](MODULE_ELABORATE.md) - lowering to Core IR
- [MODULE_DOT.md](MODULE_DOT.md) - Graphviz rendering of the tree
- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md) - the language reference
