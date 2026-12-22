# ParLang Documentation

This is the index of the ParLang documentation. If you are new to ParLang, start with the
project [README](../README.md), then come back here to find the guide you need. Most guides
here are also chapters of the ParLang book, which is built as a PDF and an EPUB.

## Reading Paths

- **I want to learn the language:** [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md), then
  [TYPE_SYSTEM.md](TYPE_SYSTEM.md), [SUM_TYPES.md](SUM_TYPES.md) and [RECORDS.md](RECORDS.md).
- **I want to use the CLI or the REPL:** [CLI_AND_REPL.md](CLI_AND_REPL.md) and
  [EDITOR_SUPPORT.md](EDITOR_SUPPORT.md).
- **I want to understand imports and the prelude:** [MODULE_MODULES.md](MODULE_MODULES.md),
  [PRELUDE.md](PRELUDE.md) and [ADR 0018](adr/0018-typed-modules-and-prelude.md).
- **I want to follow a program from source to Core:**
  [MODULE_ELABORATE.md](MODULE_ELABORATE.md),
  [CORE_OPERATIONAL_SEMANTICS.md](CORE_OPERATIONAL_SEMANTICS.md),
  [MODULE_CORE_EVAL.md](MODULE_CORE_EVAL.md) and the
  [reduction walkthrough](../book/front/reduction-walkthrough.md).
- **I want to work on the type checker:** [TYPE_INFERENCE.md](TYPE_INFERENCE.md),
  [MODULE_TYPES.md](MODULE_TYPES.md), [MODULE_TYPECHECKER.md](MODULE_TYPECHECKER.md) and
  [EXHAUSTIVENESS_CHECKING.md](EXHAUSTIVENESS_CHECKING.md).
- **I want to contribute:** [CONTRIBUTING.md](../CONTRIBUTING.md),
  [TEST_GUIDELINES.md](TEST_GUIDELINES.md) and [ARCHITECTURE.md](ARCHITECTURE.md).

## Language Reference

- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md) -- the language specification: syntax and semantics.
- [TYPE_SYSTEM.md](TYPE_SYSTEM.md) -- the type system: types, schemes, type classes and
  the built-in Eq, Ord and Show classes.
- [TYPE_INFERENCE.md](TYPE_INFERENCE.md) -- Hindley-Milner inference (Algorithm W).
- [TYPE_ANNOTATIONS.md](TYPE_ANNOTATIONS.md) -- writing explicit type annotations.
- [GENERIC_TYPES.md](GENERIC_TYPES.md) -- parametric (generic) data types.
- [SUM_TYPES.md](SUM_TYPES.md) -- algebraic data types, constructors and pattern matching.
- [RECORDS.md](RECORDS.md) -- record types, construction and field access.
- [STRINGS.md](STRINGS.md) -- characters and strings.
- [EXHAUSTIVENESS_CHECKING.md](EXHAUSTIVENESS_CHECKING.md) -- static match coverage: a
  non-exhaustive match is a type error reported at type-check time.
- [ERROR_HANDLING.md](ERROR_HANDLING.md) -- errors by pipeline stage, with their message prefixes.

## From Surface to Core

- [CORE_OPERATIONAL_SEMANTICS.md](CORE_OPERATIONAL_SEMANTICS.md) -- the operational
  semantics of the Core IR.
- [MODULE_ELABORATE.md](MODULE_ELABORATE.md) -- the elaborator from the typed AST to Core,
  including dictionary passing for type classes.
- [MODULE_CORE_LINT.md](MODULE_CORE_LINT.md) -- the Core lint (type checker for Core terms).
- [MODULE_CORE_EVAL.md](MODULE_CORE_EVAL.md) -- the CEK machine, the only Core evaluator.
- [MODULE_CORE_PRELUDE.md](MODULE_CORE_PRELUDE.md) -- the small Core seed environment used by tests.
- [KERNEL_ELIGIBILITY.md](KERNEL_ELIGIBILITY.md) -- the kernel-check analysis: could a top-level
  function later run as a GPU kernel.
- [Reduction walkthrough](../book/front/reduction-walkthrough.md) -- a program traced step
  by step through Core reduction.

## Environment and Tooling

- [CLI_AND_REPL.md](CLI_AND_REPL.md) -- command-line options, dump stages, tracing, the
  REPL and the Core REPL.
- [EDITOR_SUPPORT.md](EDITOR_SUPPORT.md) -- tree-sitter (Neovim) and bat syntax highlighting.
- [Nix flake](../book/front/nix-flake.md) -- the development shell and build outputs.

## Standard Library

- [PRELUDE.md](PRELUDE.md) -- the implicit prelude available to every program.
- [MAP_LIBRARY.md](MAP_LIBRARY.md) -- the map library and its functions.

## Inside the Interpreter

- [SYNTAX_TREE.md](SYNTAX_TREE.md) -- the surface syntax tree.
- [PARSER_GUIDE.md](PARSER_GUIDE.md) -- the combine-based parser.
- [MODULE_TYPES.md](MODULE_TYPES.md) -- type representations, type schemes and class constraints.
- [MODULE_TYPECHECKER.md](MODULE_TYPECHECKER.md) -- the type checker module.
- [MODULE_DOT.md](MODULE_DOT.md) -- Graphviz DOT output for parsed, typed and Core programs.
- [MODULE_MODULES.md](MODULE_MODULES.md) -- the module system: imports, interfaces and
  export lists.

## Project and Architecture

These documents are not part of the book.

- [ARCHITECTURE.md](ARCHITECTURE.md) -- overall architecture and component interaction.
- [API_REFERENCE.md](API_REFERENCE.md) -- the public Rust library API.
- [MODULE_EVAL.md](MODULE_EVAL.md) -- the surface tree-walking evaluator.
- [EXAMPLES.md](EXAMPLES.md) -- a guide to the example programs.
- [SECURITY.md](SECURITY.md) -- security and performance practices.
- [TEST_GUIDELINES.md](TEST_GUIDELINES.md) -- how tests are organised and written.
- [Project README](../README.md) -- overview, installation and quick start.
- [CONTRIBUTING.md](../CONTRIBUTING.md) -- code-quality and pull-request guidelines.
- [CHANGELOG.md](../CHANGELOG.md) -- release notes and changes per version.
- [AGENTS.md](../AGENTS.md) -- build commands and conventions for automated agents.
- [parlang-core README](../crates/parlang-core/README.md) -- the Core IR crate.
- [Book README](../book/README.md) -- how the book is assembled and built.

## Architecture Decision Records

| Number | Title |
|--------|-------|
| [0001](adr/0001-arc-c-eval-model.md) | Arc C Evaluation Model |
| [0002](adr/0002-arc-c4-list-encoding.md) | Arc C4 List Encoding |
| [0003](adr/0003-core-case-eliminator.md) | Core Case Eliminator |
| [0004](adr/0004-core-char-and-strings.md) | Core Char and Strings |
| [0005](adr/0005-core-type-enum.md) | Core Type Enum |
| [0006](adr/0006-core-system-f-term-erasure.md) | Type-Erased System-F Core Terms |
| [0007](adr/0007-core-explicit-typing-and-lint.md) | Core Explicit Typing and Lint |
| [0008](adr/0008-core-cek-machine.md) | Core CEK Machine |
| [0009](adr/0009-surface-to-core-elaboration.md) | Surface to Core Elaboration |
| [0010](adr/0010-kernel-eligibility-predicate.md) | Kernel Eligibility Predicate |
| [0011](adr/0011-core-kinds.md) | Core Kinds |
| [0012](adr/0012-surface-higher-kinded-types.md) | Surface Higher-Kinded Types on Core |
| [0013](adr/0013-type-classes.md) | Type Classes (Haskell 98, single-parameter) |
| [0014](adr/0014-dictionary-passing.md) | Dictionary Passing |
| [0015](adr/0015-do-notation.md) | Do-Notation |
| [0016](adr/0016-superclasses.md) | Superclasses |
| [0017](adr/0017-operators.md) | User-Defined Operators, Sections and Fixity |
| [0018](adr/0018-typed-modules-and-prelude.md) | Typed Modules and the Implicit Prelude |
| [0019](adr/0019-built-in-ord-show-and-deriving.md) | Built-in Ord, Show and Deriving |

## Design History

- [HIGHER_KINDED_TYPES_DESIGN.md](HIGHER_KINDED_TYPES_DESIGN.md) -- the early design for
  higher-kinded types and type classes, kept for history; its higher-kinded parts are
  implemented by ADRs 0011 and 0012, and its type class design is superseded by ADRs 0013
  and 0014.
- [GENERIC_TYPES_IMPLEMENTATION.md](GENERIC_TYPES_IMPLEMENTATION.md) -- historical
  record of the generic types work.

## The Book

The book collects the guides above, the generated examples chapter and the ADRs into a PDF
and an EPUB. Its chapter list is [book/chapters.txt](../book/chapters.txt).

- Build both formats with `nix build .#parlang-book`.
- Build interactively with `nix develop .#book --command bash book/build-book`, which
  writes to `book/build/`.

See the [book README](../book/README.md) for details.

## Contributing to the Documentation

- Keep the documentation consistent with the code; update a guide in the same change as
  the behaviour it describes.
- Every printed output in a guide must come from running the code or from a test.
- `README.md` and `docs/CLI_AND_REPL.md` are read by tests in `crates/parlang/src/main.rs`;
  keep them in step with the CLI.
- Book chapters are listed in `book/chapters.txt`, and the book must still build after
  your change.
- Update this index when you add, rename or retire a document.

## External Resources

- [ParLang on GitHub](https://github.com/vansweej/parlang)
- [combine parser library](https://github.com/Marwes/combine)
- [Rust documentation](https://doc.rust-lang.org/)

## License

The documentation is part of ParLang and is released under the MIT License.
