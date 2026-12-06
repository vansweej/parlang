# ADR 0018: Typed Modules and the Implicit Prelude

## Status

Accepted (TM-1, TM-2a, TM-2b, TM-3, TM-4, TM-5, TM-6a, TM-6b, TM-7a,
TM-7b, TM-7c).

Builds on `docs/adr/0013-type-classes.md`,
`docs/adr/0014-dictionary-passing.md` and
`docs/adr/0017-operators.md`.

Later changes: demangling applies to error messages, type lines, dumps,
traces and kernel-check text, but not to a program's result value, which
is printed as computed (derived `Show` already prints source names). The
`parlang-driver` runner demangles the same way.

## Context

Code was shared with the expression `load "f" in e`. The expression
was untyped, gave no privacy and could not be combined with classes.
Core elaboration rejected it, and fixity declarations did not travel
with the operators they described. Every program that needed lists or
options declared its own `List` and `Option`, so each file began with
the same boilerplate.

## Decision

- Syntax: every `.par` file is a module. A file may start with an
  export header `module (item, ...);`. Top-level imports follow it,
  in the forms `import "p";`, `import "p" (items);`,
  `import "p" hiding (items);`, `import "p" as M;` and
  `import qualified "p" as M;`. Other declarations and an optional
  body expression come after the imports. `import` and `module` are
  keywords. `qualified`, `hiding`, `as` and `deriving` are contextual
  words. A qualified reference `M.x` has no space before the dot.
- Path resolution: the importer's directory is searched first, then
  each `PARLANG_PATH` entry, then the embedded standard library. Each
  file is keyed by its canonical path and loaded only once. An import
  cycle is an error.
- Interfaces: without a header a module exports all of its own
  top-level declarations. With a header it exports exactly the listed
  items. Imports are re-exported only when they are named or covered
  by `module M`. Instances always travel. Fixities travel with the
  operators they belong to.
- Import lists: a selective list uses the same member rules as an
  export header. Hiding `T` or `C` hides the whole type or class.
  Hiding `T(A)` or `C(m)` hides only the listed members.
- Resolution order: values are looked up in local binders, then
  earlier own top-level values, then unqualified imports, then the
  prelude fallback, then built-ins. Two different origins at the same
  tier make the name `AmbiguousName`.
- Linking: the import graph is linked into one flat program. Names
  are mangled only on a collision, so the existing typecheck,
  dictionary insertion, evaluation and Core elaboration pipeline runs
  without change. Error messages demangle names again.
- REPL sessions: module texts are cached for the session, and the
  latest import or definition wins. An input may not redefine an
  imported type, constructor or class (`ImportedRedefinition`). The
  Core REPL keeps its elaborated globals in a `CoreSession` and does
  not replay the history.
- Implicit prelude: every module outside the standard library imports
  `prelude.par` as a fallback tier. Own declarations and explicit
  imports win silently. The prelude is kept minimal and has one name
  per concept (`map`, `pure`, `bind`). It has no partial functions and
  no deprecated aliases. Its class chain is Functor (`map`), then
  Applicative (`pure`, `ap`), then Monad (`bind`), with the canonical
  operators `>>=`, `<$>` and `<*>`.
- The `load` expression is removed. Top-level imports replace it.

## Alternatives rejected

- Keeping `load` next to `import`: two mechanisms would do the same job.
- Always mangling imported names: messages would be noisy, and plain
  names would break.
- Declaring a module name in the header: the path already names the
  module.
- The prelude as an ordinary import: every own `List` or `Option`
  would become `AmbiguousName`.
- Haskell's hiding semantics for `T(A)`: the simpler rule was kept.
- A built-in `List` type: users can still declare their own.
- `return` and `fmap` aliases: they would break the one-name rule.

## Consequences

- Programs share code through typed, private interfaces. Classes,
  instances and fixities can be used across files.
- Known limits:
  - The REPL caches module texts, so later edits to a loaded file are
    not seen.
  - An imported type, constructor or class cannot be redefined in the
    REPL.
  - A local `prelude.par` shadows the embedded one when it is imported
    explicitly.
  - The REPL loads the whole prelude. Only file mode tree-shakes it.
  - A qualified or selective prelude import that leaves out `List(..)`
    breaks string literals.
  - In a non-root module, `show` uses the root module's string type.

## References

- `crates/parlang/src/modules.rs`
- `crates/parlang/src/modules/source.rs`
- `crates/parlang/src/modules/graph.rs`
- `crates/parlang/src/modules/interface.rs`
- `crates/parlang/src/modules/link.rs`
- `crates/parlang/src/modules/rename.rs`
- `crates/parlang/src/modules/session.rs`
- `crates/parlang/src/pipeline.rs`
- `crates/parlang/std/prelude.par`
- `crates/parlang/examples/qualified.par`
- `crates/parlang/examples/monad_from_scratch.par`
- `docs/MODULE_MODULES.md`
- `docs/PRELUDE.md`
