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

## Inference

Inference follows Algorithm W in `crates/parlang/src/typechecker.rs`.

- Each unknown gets a fresh type variable. Solutions are kept in a
  `Substitution` (`pub(crate)`). `apply_subst` applies a substitution and
  `compose_subst` composes two of them.
- `unify` solves equations between two types and runs the occurs check, so
  infinite types are rejected. `unify_pairwise` unifies records, tuples and
  sum types component by component. `unify_var_app` handles applied type
  variables.
- At `let`, `infer_let` generalises the bound type with
  `generalize_constrained`. Top-level declarations are generalised the same
  way. `generalize` and `instantiate` convert between types and schemes; a
  scheme gets fresh variables each time a name is used.
- `infer_rec` binds the recursive name to one fresh variable. It infers the
  body, then unifies. Nothing is generalised inside the body, so `rec` is
  monomorphic in its own body (no polymorphic recursion).

## Operators and Defaulting

`infer_binop` handles comparisons:

- `==` and `!=` unify their operands, record an `Eq t` constraint and
  return `Bool`.
- `<`, `<=`, `>` and `>=` record an `Ord t` constraint.

`infer_arith_binop` handles `+`, `-`, `*` and `/`. These operators have no
class. If one operand is `Int` or `Float`, the other operand must have the
same type. If both are unknown, they default to `Int`. Any other case is a
unification error against `Int`. Apart from this arithmetic default and
output defaulting, the checker does no defaulting.

## Classes and Instances

`builtin_classes` seeds three classes:

- `Eq`, with method `eq`.
- `Ord`, which has superclass `Eq` and method `compare`.
- `Show`. `refresh_show_method` installs its methods once a string type
  exists.

Class data lives in `ClassInfo`, `MethodInfo` and `InstanceInfo`.
`superclass_closure` computes the set of superclasses.

`builtin_instances` holds these instances:

- Eq: Int, Bool, Char, Float, Ordering, Unit.
- Ord: Int, Char, Float, Ordering, Unit. There is no Ord instance for Bool.
- Show: Int, Float, Char, Bool, Ordering, Unit.

`matching_instance` matches `Eq`, `Ord` and `Show` structurally for every
tuple and every non-empty record. The instance context requires the same
class on each component (see `structural_parts`).
`refresh_show_list_instance` adds `Show a => Show (List a)` for the string
owner type when no overlapping instance exists.

`check_class_decl` and `check_instance_decl` check user classes and
instances. A user class cannot be named `Eq`, `Ord` or `Show`
(`DuplicateClass`). When a string type exists, which the implicit prelude
provides, a class method named `show` is rejected with `DuplicateMethod`.

These are the class-related errors: `NoInstance`, `AmbiguousConstraint`,
`DuplicateClass`, `DuplicateMethod`, `MethodSignatureMissingClassParam`,
`UnknownClass`, `InvalidInstanceHead`, `TypeSynonymInstance`,
`DuplicateInstance`, `InvalidInstanceContext`, `InvalidSuperclassContext`,
`UnknownInstanceMethod`, `DuplicateInstanceMethod`,
`MissingInstanceMethod` and `InstanceMethodTooSpecific`.

## Constraints and Dictionaries

`want` adds a constraint to the `wanted` list. At generalisation,
`reduce_constraints` and `generalize_constrained` move the constraints into
`TypeScheme.constraints`. The checker reports `AmbiguousConstraint` in two
cases:

- A leftover constraint's variable is neither generalised nor fixed by the
  environment.
- In output mode, a constraint blocks defaulting.

The typed program records `method_uses` and `body_constraints`
(`typed_ast.rs`). `insert_dictionaries` in `dictionary/program.rs` reads
them and makes two changes:

- Instances become dictionary `let`s.
- Constrained `let`s become dictionary lambdas.

Both evaluators then run the resulting dictionary-passing program.

## Deriving

`deriving` is a field of top-level `data` declarations only.
`check_derived_instances` runs these steps:

1. `derive::validate_deriving` accepts only `Eq`, `Ord` and `Show` and
   rejects duplicates.
2. Every type parameter must have kind `*`.
3. `derive::derive_instances` builds the instances in `Eq`, `Ord`, `Show`
   order. Each instance is checked by `check_instance_decl`, like a user
   instance.

Derived `Show` is skipped when the built-in `show` method is missing (no
string type is in scope) or when the string type is declared later in the
same program. `CannotDerive` gives one of these reasons:

- "only Eq, Ord and Show can be derived"
- "the class is listed more than once"
- "type parameter p has kind k, not *"

```parlang
-- Eq, Ord and Show instances are derived for Color
data Color = Red | Green deriving (Eq, Ord, Show);
compare Red Green
```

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
