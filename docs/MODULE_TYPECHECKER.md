# Type Checker Module (crates/parlang/src/typechecker.rs)

The type checker infers types for ParLang programs. It uses Algorithm W
(Hindley-Milner inference) extended with type classes. Type checking is
mandatory: it runs before evaluation in file mode, in both REPLs (surface
and Core), and on every Core path (`core_of_program`, `run_core`).

## Overview

The checker covers:

- expressions, with let-polymorphism
- top-level declarations
- data types and their kinds
- type aliases
- records and tuples
- classes and instances
- `deriving` clauses
- static match exhaustiveness
- program output, which is printed through `Show`

Helper modules:

| File | Role |
|------|------|
| `types.rs` | Type representations (`Type`, `TypeScheme`, `TypeVar`) |
| `kind_check.rs` | Kind inference (`infer_data_kinds`, `infer_class_param_kind`) |
| `derive.rs` | Deriving: `validate_deriving`, `derive_instances` |
| `match_coverage.rs` | Match exhaustiveness: `check_match` |
| `typed_ast.rs` | `TypedExpr`, `TypedDecl`, `TypedProgram`, `typed_program_to_text` |
| `output.rs` | `prints_natively`: which result types print without `Show` |

`TypeError` (an enum in `typechecker.rs`) has 36 variants. Its `Display`
implementation in the same file renders the messages users see.

## Where It Runs

The checker sits in the middle of the pipeline:

1. Parse the source into a `Program`.
2. The module loader (`load_graph` in `modules.rs`, `link` in
   `modules/link.rs`) links the import graph and the implicit prelude
   (the embedded `crates/parlang/std/prelude.par`) into one flat program.
   An imported name is renamed to `#module.name` (`module` is the cleaned
   file stem) only when more than one module defines it; in the REPL every
   imported name is renamed. File-mode dumps and errors show the original
   names.
3. Type check the linked program.
4. Dictionary insertion (`insert_dictionaries` in `dictionary/program.rs`)
   consumes the typed program.
5. Evaluate on the surface evaluator, or elaborate to Core.

Callers:

| Caller | Function used |
|--------|---------------|
| File mode and `--core` (`typecheck_output` in `pipeline.rs`) | `typecheck_program_output_with_env` |
| Surface REPL (`evaluate_repl_input` in `main.rs`) | `typecheck_program_output_with_env` |
| Core REPL (`CoreSession::run_input` in `pipeline.rs`) | `typecheck_program_output_with_env` |
| `--dump --stage typed` | `typecheck_program_typed` |
| Core and lint dumps, `trace`, `kernel-check` | `typecheck_program_typed_with_env` |

Because imports are linked before checking, a `Decl::Import` should never
reach `check_top_level_program`. If one does, the checker returns
`UnresolvedImport` as an invariant guard. `Decl::Module` and `Decl::Fixity`
are skipped there.

The surface REPL prints `Type: <type>` before each value; the Core REPL
prints only the value. Neither has a `:type` command. To see the types of
all declarations, run `parlang FILE --dump --stage typed`.

## Entry Points

| Function | Purpose |
|----------|---------|
| `infer(expr, env)` | Core of Algorithm W: returns `(Type, Substitution)` |
| `typecheck(expr)` | Infer the type of one expression |
| `typecheck_typed(expr)` | Infer one expression and return a `TypedExpr` |
| `typecheck_program(program)` | Check a program and return its result type |
| `typecheck_program_with_env(program, env)` | Same, with a caller-supplied `TypeEnv` |
| `typecheck_program_typed(program)` | Check a program and return a `TypedProgram` |
| `typecheck_program_typed_with_env(program, env)` | Typed program, caller-supplied env |
| `typecheck_program_output_with_env(program, env)` | Returns `(TypedProgram, Type)` for output |

All of them return `Result<_, TypeError>`. The last two share
`check_top_level_program`.

`crates/parlang/src/lib.rs` re-exports `typecheck`, `typecheck_program`,
`typecheck_program_typed`, `typecheck_program_typed_with_env`,
`typecheck_program_with_env`, `typecheck_typed`, `TypeEnv` and `TypeError`.
It does not re-export `infer` or `typecheck_program_output_with_env`.

## The Type Environment

`TypeEnv` (top of `typechecker.rs`) carries all checker state:

| Field | Holds |
|-------|-------|
| `bindings` | name -> `TypeScheme` |
| `next_var` | fresh type variable counter |
| `type_aliases` | alias -> resolved type |
| `constructors` | constructor -> `ConstructorInfo` |
| `data_kinds` | data type -> parameter kinds |
| `instances` | class -> instances (built-ins first) |
| `classes` | declared classes, seeded with `Eq`, `Ord`, `Show` |
| `methods` | method -> class and scheme |
| `method_uses` | methods referenced by name (shared via `Rc` across clones) |
| `wanted` | constraints waiting to be solved (shared via `Rc`) |
| `strings` | string-literal constructor names |
| `show_list` | owner of the seeded `Show (List a)` instance |

## See Also

- [Types Module](MODULE_TYPES.md)
- [Syntax Tree Guide](SYNTAX_TREE.md)
- [Parser Guide](PARSER_GUIDE.md)
- [CLI and REPL](CLI_AND_REPL.md)
- [Type System](TYPE_SYSTEM.md)
- [Type Inference](TYPE_INFERENCE.md)
- [Exhaustiveness Checking](EXHAUSTIVENESS_CHECKING.md)
- [Modules](MODULE_MODULES.md)
- [Elaboration](MODULE_ELABORATE.md)
- [DOT Module](MODULE_DOT.md)
- [ADR 0013: Type classes](adr/0013-type-classes.md)
- [ADR 0014: Dictionary passing](adr/0014-dictionary-passing.md)
- [ADR 0019: Built-in Ord, Show and deriving](adr/0019-built-in-ord-show-and-deriving.md)
