# Evaluator Module (crates/parlang/src/eval.rs)

## Overview

The surface evaluator is a strict, call-by-value tree-walking interpreter
over the surface AST. It walks each expression directly and produces a
runtime value. ParLang has a second evaluator, the Core CEK machine in
parlang-core; see `MODULE_CORE_EVAL.md`. Both paths print the same output.

## What the Evaluator Receives

The front end prepares every program before the evaluator sees it:

1. Imports and the prelude are linked into one program by the module loader.
2. Hindley-Milner inference, deriving and match coverage checks run.
3. Class constraints are resolved by inserting dictionaries.
4. Dictionaries are erased back to an untyped Program.

Erasure (dictionary/erase.rs) turns each instance dictionary into a
recursive binding of a record and drops class declarations. At runtime,
overloading is ordinary dictionary passing over records and closures. The
entry points are `pipeline::prepare_surface` and `pipeline::surface_program`.

## Values

| Variant | Meaning |
|---------|---------|
| `Int` | 64-bit signed integer |
| `Bool` | Boolean |
| `Char` | Unicode scalar value |
| `Float` | 64-bit float |
| `Closure` | Parameter, Rc-shared body and captured environment |
| `RecClosure` | Like Closure, plus its own name for recursion |
| `PeeledClosure` | Parameter, Rc-shared root body, fun layers to descend, captured environment |
| `Tuple` | Ordered sequence of values, shared as `Rc<[Value]>` |
| `Record` | Map from field name to value, shared as `Rc<HashMap<String, Value>>` |
| `Variant` | Constructor name plus payload values, shared as `Rc<[Value]>` |

Payloads are reference-counted, so cloning a value (variable lookup,
environment capture) is O(1) per value rather than a deep copy. Build them
with `Value::tuple`, `Value::record` and `Value::variant`.

The Display impl on Value is a raw debug-style rendering. It is not the
program output; see Show Primitives and Output.

### Value sharing

Runtime values share structure instead of copying it. Environment frames
are Rc-shared (extend is O(1)), Tuple, Record and Variant payloads are
Rc-shared, and Closure, RecClosure and PeeledClosure hold their body as
`Rc<Expr>`. Cloning a value, looking up a variable and re-binding a recursive
closure are reference-count bumps. `eval_with_tco` walks the body by
reference, so tail iterations copy no syntax. Partial application of a
RecClosure, and applying any closure whose body is itself a fun, return a
PeeledClosure: it shares the root body and records how many fun layers to
descend, so no body is copied. A fun evaluated under a let, if, match or
argument position, and a rec expression, still copy their body once per
evaluation of that expression; sharing those needs a shared AST and is
post-freeze work. The non-ignored `value_sharing_is_linear` test in
`crates/parlang/tests/value_sharing_bench.rs` guards linear peak memory; the
ignored `value_sharing_report` prints the per-workload table. Dropping a long
runtime value or environment chain is iterative (worklist teardown in the
Fields, RecordFields and Environment Drop impls), so it never overflows the
native stack.

## Environments

An Environment is a frame of bindings plus a constructor registry. A frame
has an optional parent and an optional fallback, both shared through Rc.

```text
 child frame --parent--> parent frame --parent--> ...
      |
      +--fallback--> other environment (used after the parent chain)
```

| Function | Behaviour |
|----------|-----------|
| `Environment::new` | Empty frame |
| `bind` | Mutates the current frame, copying it first only when it is shared |
| `lookup` | Bindings, then parent chain, then fallback |
| `extend` | New child frame that shares the parent through Rc |
| `merge` | The other env becomes the parent, self the fallback |
| `register_constructor` | Records a ConstructorInfo (type name, arity) |
| `lookup_constructor`, `get_constructor` | Find a constructor by name |
| `get_constructors_for_type` | All constructors of one data type |

Every frame lives behind an Rc, so cloning an Environment, extend and merge
are O(1): they allocate one new frame and share the existing frames instead
of copying any binding map. `bind` and `register_constructor` copy the nearest
frame on write only when another environment still shares it, so closures
capture environments cheaply.

## Evaluating a Program

`eval_program` evaluates a program in a given environment and returns its
value; `eval_program_with_env` also returns the extended environment. Both call
`extend_env_with_program`. That function first registers every data
constructor, then evaluates the top-level lets in source order. Data, type
alias, fixity and module declarations have no runtime effect. Type aliases
are transparent. The body is then evaluated. A program without a body
yields Int(0).

## Expressions

`eval` starts `eval_inner` at depth 0. `eval_inner` dispatches on the expression.

| Form | Function |
|------|----------|
| Application | eval_app, apply_value_spine, apply_closure_body, apply_rec_closure |
| Recursive binding | eval_rec |
| If | eval_if |
| Match | eval_match, match_pattern |
| Record literal | eval_record |
| Field access | eval_field_access |
| Tuple projection | eval_tuple_proj |
| Constructor | eval_constructor |
| Data definition in an expression | eval_type_def |
| Ordering constructors LT/EQ/GT | builtin_constructor |
| Binary operator | eval_binop |

## Functions, Recursion and Tail Calls

A lambda evaluates to a Closure. A rec binding evaluates to a RecClosure
that can find itself by name. Tail calls are handled by `eval_with_tco`,
which loops instead of recursing. When a saturated call to the recursive
name is in tail position, `bind_rec_params` rebinds the parameters and the
loop continues. The branches of if, the body of let and the arms of match
stay in tail position. Helpers:

- `collect_app_spine` flattens a nested application into head and arguments.
- `is_tail_call_to` checks that a call targets the current rec name.
- `peel_rec_params` and `rec_arity` find the parameter list of a rec function.
- `descend_fun_layers` and `apply_closure_body` apply a `PeeledClosure` by reference.

## Pattern Matching

`eval_match` tries each arm in order. `match_pattern` tests one pattern and
returns the new bindings when it matches. Patterns cover literals,
variables, wildcards, tuples, records and constructors. Constructor arity
is checked against the registry. The type checker proves coverage, so the
no-arm-matched error should not occur for checked programs.

## Arithmetic and Comparison

eval_binop handles operators on primitive values:

- Int add, subtract, multiply and divide use checked arithmetic. Overflow
  is a TypeError whose message starts with Integer overflow in.
- Int or Float division by zero is DivisionByZero.
- Float equality is bit-exact, matching the Core machine.
- Int, Float and Char support all comparisons; Bool supports == and !=.

Operators on other types (for example tuples or data types) are resolved by
the front end through Eq and Ord class dictionaries (dictionary/insert.rs).
After erasure these are ordinary calls into dictionary records. Any other
operand combination that reaches `eval_binop` is a TypeError.

## Show Primitives and Output

The primitives $show_len, $show_at and
$show_string are handled by `eval_show_prim`. `eval_constructor` checks for
them first. They use `parlang_core::show_text`, so the text matches the
Core machine. $show_string q xs (`eval_show_string`) shows a whole string:
it walks the List Char xs in a loop and builds the quoted, escaped text
with the constructor names of the one-char string q, so String show is
linear.

Printing is done by output.rs. `surface_output` prints the result.
`prints_natively` decides whether a value is printed directly or decoded
from its show string. The output is identical to `core_output` on the Core
path.

## Errors

| EvalError | Cause | Reachable after type checking? |
|-----------|-------|--------------------------------|
| `UnboundVariable` | Name not in scope | No, rejected by the checker |
| `TypeError` | Bad operands; also integer overflow | Yes, for overflow |
| `DivisionByZero` | Division by zero | Yes |
| `UnresolvedImport` | Import not linked by the loader | No, the loader links |
| `IndexOutOfBounds` | Tuple projection or show-primitive index out of range | No |
| `FieldNotFound` | Missing record field | No |
| `RecordExpected` | Field access on a non-record | No |
| `UnknownConstructor` | Unregistered constructor | No |
| `ConstructorArityMismatch` | Wrong payload count | No |
| `PatternMatchNonExhaustive` | No arm matched | No, coverage is checked |
| `RecursionLimit` | Depth guard exceeded | Yes |
| `StepLimit` | Opt-in step budget (--fuel) exhausted | Yes, with --fuel |
| `ClassesNotExecutable` | Class or instance not erased | No, erasure drops them |

The unreachable variants guard direct library use on unchecked ASTs.

## Limits

- Depth guard: `charge_eval_entry` returns `RecursionLimit` past
  `DEFAULT_MAX_EVAL_DEPTH` (4000). It runs on every `eval_inner` entry and on
  each fun layer that `apply_closure_body` peels into a `PeeledClosure`. Tests
  can lower the limit. Tail calls do not add depth, and neither does the
  last argument of a constructor: `eval_constructor` walks a right-nested
  constructor spine (such as the Cons chain of a string literal)
  iteratively and builds the values bottom-up.
- Step budget: `eval_program_with_fuel` and `eval_program_with_env_and_fuel`
  install an opt-in thread-local budget; each `charge_eval_entry` call and
  each `eval_with_tco` iteration spends one step, and `StepLimit` is returned
  when it runs out. Without a budget nothing is counted.
- Stack: `run_on_evaluator_stack` runs the evaluator on a worker thread with
  a 256 MiB stack (`EVALUATOR_STACK_SIZE`). `EvaluatorStackError` reports a
  spawn failure or a worker panic.
- Without a step budget, a non-terminating tail loop runs forever.

## Callers

| Caller | Path |
|--------|------|
| CLI file mode | `prepare_surface`, `run_on_evaluator_stack` with `eval_program`, `surface_output` |
| Surface REPL | `typecheck_program_output_with_env`, `surface_program`, `eval_program_with_env`, `surface_output` |
| parlang-driver | Same as CLI file mode |

## Testing

Unit tests live at the end of eval.rs. Integration tests under
crates/parlang/tests that exercise the evaluator include
`eval_advanced_tests`, `overflow_tests`, `integration_tests`, `unit_tests`,
`examples_execution_tests`, `error_edge_cases_tests`, `record_tests`,
`sum_type_tests`, `float_tests`, `top_level_decl_tests`, `data_keyword_tests`,
`type_alias_tests`, `mandatory_typecheck_guard` and `cli_tests`.

## See Also

- `MODULE_CORE_EVAL.md` - the Core CEK machine
- `MODULE_TYPECHECKER.md` - inference that runs before evaluation
- `MODULE_MODULES.md` - import linking
- ARCHITECTURE.md - overall pipeline
- `API_REFERENCE.md` - public functions
