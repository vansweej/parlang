# Module System

## Purpose

`crates/parlang/src/modules.rs` and its submodules in
`crates/parlang/src/modules/` implement ParLang's module system. Every
`.par` file is a module. The module system loads the import graph of a
program, computes the interface of each module, resolves every name
and links the graph into one flat program. The rest of the pipeline
does not know that modules exist.

## Pipeline position

```
source file
  -> load_graph       (parse each module once, depth first)
  -> interfaces       (exports, import scopes, prelude fallback)
  -> link             (rename, mangle on collision, shake prelude)
  -> typecheck -> dictionary insertion -> eval / elaborate
```

`crates/parlang/src/pipeline.rs` exposes the entry points
`link_imports` and `link_file_imports`. File mode, `--core`, `trace`,
the kernel check and `parlang-driver` all use them. The REPLs use
`Session`.

## Files and public API

- `source.rs`: the `ModuleSource` trait (`resolve`, `read`).
  - `FsSource` reads from disk and from the embedded standard library
    (`new`, `from_env`, `with_std`).
  - `MemorySource` serves files from memory for tests and embedders
    (`new`, `with_file`, `with_search_path`).
  - `search_path_from` splits `PARLANG_PATH`.
  - `PRELUDE_KEY`, `PRELUDE_SOURCE`, `MAP_SOURCE` and `STD_MODULES`
    describe the embedded standard library.
- `graph.rs`: `load_graph` and `load_graph_with` (the second takes
  root base fixities for the REPL). `ROOT_KEY` is `<input>`.
  `LoadedModule` has the fields `key`, `name`, `program`, `imports`,
  `scope`, `own` and `interface`. `ModuleGraph` holds `modules` and
  `fixities`, and `root()` returns the root module.
- `interface.rs`: pure code with no IO. It defines `Origin` (the
  defining module and the source name), `TypeEntry`, `ClassEntry`,
  `Interface`, `Names`, `Scope` (`unqualified`, `qualified`,
  `fallback`) and `ResolvedImport`, plus the functions
  `own_interface`, `import_scope`, `export_interface` and
  `fallback_names`.
- `link.rs`: `link` returns `Linked { program, renamed }`, and
  `Linked::demangle` reverses mangling for messages (the REPL uses
  `Session::demangle`). The prelude shaker (`shake_prelude`) also
  lives here. `link` records the constructors behind string literals
  in `StringNames`, which is defined in `crates/parlang/src/ast.rs`.
- `rename.rs`: the crate-private renamer that implements the lookup
  order.
- `session.rs`: `Session` (`is_empty`, `has_imports`, `process`,
  `demangle`) and `Pending` (`program`, `session`, `fixities`) for the
  REPLs.

## Loading the graph

`load_graph` starts at the root and walks imports depth first. Each
file is read once, keyed by its canonical path, so diamond-shaped
imports are fine. An import cycle is an error. Each module is parsed
with the fixities that its imports bring into unqualified scope, so an
imported operator keeps its declared precedence.

`FsSource` resolves an import path in this order:

1. the importer's directory (for the root, the file's directory; in
   the REPL, the current directory);
2. each `PARLANG_PATH` entry (split like `PATH`, with empty entries
   skipped);
3. the embedded standard library (`prelude.par` and `map.par`, with
   the keys `std:prelude.par` and `std:map.par`).

An import inside a standard library module resolves only inside the
standard library. A local `prelude.par` wins over the embedded one
for `import "prelude.par"`. The spelling `std:...` cannot be imported
from disk.

## Interfaces and scopes

A module with no export header exports all of its own top-level
declarations: values, data types with all their constructors, type
aliases, classes with their methods, and the fixities of exported
operators. With a header, the module exports exactly the listed items.
Items resolve against the module's own entities first, then against
its unqualified imports, but never against the prelude fallback.
Instances are never part of an interface: they are linked from every
loaded module.

`import_scope` turns each import into names in a `Scope`. Unqualified
names come from plain, selective, hiding and aliased imports. Qualified
names come from aliased and qualified imports. Prelude names go in the
fallback tier.

## Name resolution

Values are looked up in this order: local binders, then own top-level
values defined earlier, then unqualified imports, then the prelude
fallback, then built-ins. Constructors, types and classes are looked
up in the whole module first, then in imports, then in the fallback,
then in built-ins. Two different origins at the same tier make the
name `AmbiguousName`, and no origin at all makes it `NotInScope`. The
same entity reached by two paths is not ambiguous.

## Linking and mangling

`link` produces one flat program. An entity keeps its source name
unless another entity or a built-in claims the same name in the same
namespace. Values (including methods), constructors, types and classes
are separate namespaces. When names collide, the root module's entity
and the built-ins keep the plain name, and the others become
`#<prefix>.<name>`. The prefix is the sanitised file stem:

- every character outside `[A-Za-z0-9_]` becomes `_`;
- `m_` is added in front when the stem is empty or starts with a digit;
- `_2`, `_3` and so on are added when the prefix is already taken;
- the root's prefix is `main`.

Error messages print `#m.x` as `m.x`. The trailing body expressions of
imported modules are ignored. Fixity, module and import declarations
are dropped from the linked program. A file with no imports that does
not use the prelude links to itself unchanged.

## The implicit prelude and tree-shaking

Every module outside the standard library imports `prelude.par`
implicitly, in the fallback tier. An explicit import that resolves to
the standard prelude replaces the implicit one, together with its
selection, hiding or alias. In file mode the linker shakes the prelude
and keeps only reachable declarations. It keeps an instance only when
both its class and its head type are reached or are not defined by the
prelude. String literals desugar to `Cons` and `Nil` by plain name, so
an own `data List a = Nil | Cons a (List a)` also works. See
`docs/PRELUDE.md`.

## REPL sessions

`Session` drives imports in both REPLs. Each module is loaded once per
session and its text is cached, while paths are still resolved again
on each input. Every imported entity is mangled with a stable prefix.
The latest import or definition wins. An input may not define a
constructor, type or class that one of its own imports or an earlier
import provides (`ImportedRedefinition`). Values may be redefined.
Because the prelude is a fallback and not an import, the REPL may
redefine prelude types, constructors and classes. The whole prelude is
linked on the first input.

## Errors

`ModuleError` covers these cases:

- `NotFound`, `Read` (also for non-regular files and files over the
  8 MiB size limit) and `Parse`;
- `Cycle` (for example `import cycle: a -> b -> a`);
- `ImportTooDeep` (an import chain longer than 256 modules, the root
  included);
- `FixityConflict`;
- `NotExported`, `UnknownExport`, `UnknownAlias` and
  `AmbiguousExport`;
- `NotInScope`, `AmbiguousName` and `UnknownQualifier`;
- `ImportedRedefinition`.

In messages the root module is named `<input>`. File mode prints
`module error: <message>`, and the REPL prints
`Module error: <message>`.

## Testing

Unit tests live in-file in each `modules/*.rs` file. They build import
graphs with `MemorySource`, so no files on disk are needed. End-to-end
behaviour is covered by the examples and by the driver fixtures
`import_lib.par` and `import_main.par`.

## References

- `docs/adr/0018-typed-modules-and-prelude.md`
- `docs/PRELUDE.md`
- `crates/parlang/src/pipeline.rs`
- `crates/parlang/examples/qualified.par`
