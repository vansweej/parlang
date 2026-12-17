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

`TypeError` (an enum in `typechecker.rs`) has 37 variants. Its `Display`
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
| `bindings` | top-level name -> `TypeScheme` |
| `locals` | local name -> `TypeScheme` (shadows `bindings`) |
| `top_level_vars` | superset of the variables in `bindings` |
| `top_level_free` | superset of the free variables in `bindings` |
| `next_var` | fresh type variable counter (shared via `Rc` across clones) |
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

The tables from `type_aliases` to `methods`, the two binding tables and
the two variable sets are all `Rc`-shared and copied on write
(`Rc::make_mut`), so cloning a `TypeEnv` copies no table. Top-level and
REPL bindings live in `bindings` (`bind`). Lambda parameters, `let`,
`rec` and match-arm names live in `locals` (`extend` and the private
`bind_local`). A local shadows a top-level name, and `bind` drops the
local it replaces, so the visible scheme is always the one bound last.
Binding a local copies only the few locals.

`bind` also records the variables of each top-level scheme in
`top_level_vars` (all of them) and `top_level_free` (the free ones).
Both are supersets: a replaced binding leaves stale entries, which cost
only a slower path. They are recomputed exactly whenever a substitution
rewrites a top-level scheme.
Because every clone shares `next_var`, a variable issued inside a cloned
environment is never issued again, and no counter merge-back is needed.

## Inference

Inference follows Algorithm W in `crates/parlang/src/typechecker.rs`.

- Each unknown gets a fresh type variable. Solutions are kept in a
  `Substitution` (`pub(crate)`). `apply_subst` applies a substitution.
  Accumulators are composed in place with `compose_subst_into`, and two
  owned substitutions with `compose_owned`, so no substitution is cloned.
  `infer_constructor` also infers literal and
  nested-constructor arguments without cloning the environment, so long
  constructor chains such as desugared string literals check in linear time.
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
- `apply_subst_env` skips an empty substitution. It visits the top-level
  table only when the substitution binds a variable of `top_level_vars`,
  and copies a table only when one of its schemes changes. `free_vars`
  scans the top-level table only when `top_level_free` is non-empty,
  which needs an open top-level scheme. `generalize_constrained` builds
  the free variables once. `apply_subst` returns a clone for an empty
  substitution, and `unify` skips it in the function case. Checking many
  closed top-level declarations is therefore linear in time and space.
- A curried application spine of `n` arguments stays quadratic. Every
  typed node stores its full `Type`, and the types along the spine grow
  with `n`, so the output alone is quadratic. Sharing types through `Rc`
  (a `Type::Fun` with `Rc` children) is post-freeze work.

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

## Strings and Program Output

String literals are typed through the constructors named in
`Program::strings` (`StringNames`, see `ast.rs`). By default these are
`Cons` and `Nil` from the prelude `List`. The module linker renames them
when needed. The names are copied into `env.strings`. If `show` is used and
no data type with one type parameter owns both constructors, checking fails
with `NoStringType`.

`typecheck_program_output_with_env` checks the program body for output:

- If the body's type prints natively (`output::prints_natively`), the body
  is checked as it is. Native types are `Int`, `Bool`, `Char`, `Float`,
  `Unit`, `Ordering`, and tuples or non-empty records of those types.
- Any other body is checked as `show` applied to the body, so the printed
  result is the text that `show` returns.
- Output defaulting: a first-order type variable in the shown type defaults
  to `Unit` when every remaining constraint on it is `Show`, `Eq` or `Ord`
  at a bare variable. This works like GHCi's extended defaulting and is
  used only for output.
- A body whose type has no `Show` instance, such as a function, fails with
  `NoInstance` (`no instance for Show ...`).

The function returns the type before defaulting. If checking fails, the
environment is left unchanged.

## Exhaustiveness

`check_arm_coverage` calls `match_coverage::check_match` on every `match`.
If a case is missing, checking fails with the type error
`NonExhaustiveMatch`. The error carries witness patterns, and its message
reads `Non-exhaustive match: missing p1, p2`. The check is static: it runs
at type-check time, before evaluation starts.

## Seeing Inferred Types

```bash
parlang prog.par --dump --stage typed
```

This command prints the typed AST through `typed_ast::typed_program_to_text`.
The root line is `Program : <type>`. Each node is printed as
`<role>: <Label> : <type>`, and each let declaration and class method
shows its type scheme.
For example, for this program:

```parlang
-- identity, then use it
let id = fun x -> x;
id 1
```

the output contains a line with `decl 0: Let id : forall t`.
`--dump-dot --stage typed` draws the same tree as a graph (see
`MODULE_DOT.md`). The surface REPL also prints `Type: <type>` for each
input that has a body (see `CLI_AND_REPL.md`).

## Type Errors

In file mode and in the Core REPL, messages are prefixed with
`type error: `. In the surface REPL, the prefix is `Type error: ` (see
`CLI_AND_REPL.md`).

| # | Variant | Message |
|---|---------|---------|
| 1 | `UnboundVariable` | Unbound variable: {name} |
| 2 | `UnificationError` | Cannot unify types: {t1} and {t2} |
| 3 | `OccursCheckFailed` | Occurs check failed: t{n} occurs in {ty} |
| 4 | `RecursionRequiresAnnotation` | Recursive functions require type annotations |
| 5 | `FieldNotFound` | Field '{f}' not found. Available fields: [...] |
| 6 | `RecordExpected` | Expected record type, got {got} |
| 7 | `RecordFieldMismatch` | Record types have different fields |
| 8 | `ConstructorArityMismatch` | Constructor '{n}' expects {e} arguments, but got {a} |
| 9 | `TypeAliasCycle` | Type alias cycle detected: a -> b |
| 10 | `DuplicateTypeName` | Duplicate type name: {n} |
| 11 | `DuplicateConstructor` | Duplicate constructor: {n} |
| 12 | `TupleIndexOutOfBounds` | Tuple index {i} out of bounds for tuple of arity {n} |
| 13 | `TupleExpected` | Expected tuple type, got {got} |
| 14 | `UnknownConstructor` | Unknown constructor: {n} |
| 15 | `TypeConstructorArityMismatch` | Type constructor '{n}' expects {e} type arguments, ... |
| 16 | `TypeAliasInDataPayload` | Type alias cannot be applied in a data payload: {n} |
| 17 | `KindMismatch` | Kind mismatch for {ty}: expected kind {e}, found {f} |
| 18 | `NonExhaustiveMatch` | Non-exhaustive match: missing {a, b} |
| 19 | `NoInstance` | no instance for {c} |
| 20 | `AmbiguousConstraint` | ambiguous type variable in constraint {c} |
| 21 | `DuplicateClass` | Duplicate class: {n} |
| 22 | `DuplicateMethod` | Duplicate class method: {n} |
| 23 | `MethodSignatureMissingClassParam` | Method '{m}' of class {c} does not mention ... |
| 24 | `UnknownClass` | Unknown class: {n} |
| 25 | `InvalidInstanceHead` | Invalid instance head in {i}: expected a type constructor ... |
| 26 | `TypeSynonymInstance` | Type synonym in instance head: {i} |
| 27 | `DuplicateInstance` | Duplicate instance: {i} |
| 28 | `InvalidInstanceContext` | Instance context {c} must constrain a type variable ... |
| 29 | `InvalidSuperclassContext` | Superclass context {c} must constrain the class parameter once |
| 30 | `UnknownInstanceMethod` | Instance {i} defines '{m}', which is not a method of its class |
| 31 | `DuplicateInstanceMethod` | Instance {i} defines method '{m}' more than once |
| 32 | `MissingInstanceMethod` | Instance {i} does not define method '{m}' |
| 33 | `InstanceMethodTooSpecific` | Method '{m}' of instance {i} is less polymorphic ... |
| 34 | `UnresolvedImport` | unresolved import "{p}": imports are linked by the module loader ... |
| 35 | `NoStringType` | show needs a string type: no data type with one type parameter ... |
| 36 | `CannotDerive` | cannot derive {class} for {ty}: {reason} |
| 37 | `UndeclaredTypeVariable` | Undeclared type variable {v} in data declaration {t} |

The checker never constructs `RecursionRequiresAnnotation`; the variant
exists but is unused. `UnresolvedImport` is an invariant guard: imports are
linked by the module loader before type checking, so it should not occur.

## Limitations

- There is no polymorphic recursion.
- There is no `Num` class. Arithmetic works on `Int` or `Float`, and
  defaults to `Int`.
- Constraints are reduced only by instance and superclass resolution. No
  other constraint simplification is done.
- Classes take exactly one type parameter. Multi-parameter classes are not
  supported.
- The REPL has no `:type` command. Use `--dump --stage typed` instead.
- Long application spines check in quadratic time and space; `Rc`-shared
  types are post-freeze work (see Inference).

## Testing

`typechecker.rs` contains more than 100 `#[test]` functions in its in-file
test module. The integration tests in `crates/parlang/tests` that cover the
type checker are:
`typechecker_advanced_tests`, `type_inference_tests`, `type_annotation_tests`,
`type_alias_tests`, `generic_types_tests`, `exhaustiveness_tests`,
`exhaustiveness_advanced_tests`, `exhaustiveness_proof_tests`,
`sum_type_tests`, `data_keyword_tests`, `record_tests`,
`top_level_decl_tests`, `error_edge_cases_tests` and `cli_tests`.

```bash
cargo test -p parlang --lib typechecker::tests
cargo test -p parlang --test type_inference_tests
```

Run these commands through the memory-contained wrapper described in
`AGENTS.md`.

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
