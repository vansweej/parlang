use parlang::{
    eval_program, run_on_evaluator_stack, typecheck_program, typecheck_program_typed, BinOp,
    Environment, Type, TypedDecl, TypedExpr, TypedExprKind, Value,
};
use parlang_core::Value as CoreValue;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

fn example_source(relative_path: &str) -> Result<String, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative_path);
    fs::read_to_string(path).map_err(|error| error.to_string())
}

/// Parse an example the way the CLI does, linking its imports. Imports
/// resolve against the examples directory, where every importing example
/// lives.
fn parse_program(source: &str) -> Result<parlang::Program, String> {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    match parlang::pipeline::link_imports(&examples, None, source)? {
        Some(linked) => Ok(linked.program),
        None => parlang::parse_program(source),
    }
}

/// The program the surface evaluator runs for `program`, as the CLI selects
/// it: type checked, then passed through `parlang::pipeline::surface_program`.
fn runnable_program(program: &parlang::Program) -> Result<parlang::Program, String> {
    let mut env = parlang::TypeEnv::new();
    let typed = parlang::typecheck_program_typed_with_env(program, &mut env)
        .map_err(|error| error.to_string())?;
    parlang::pipeline::surface_program(program, &typed, &env)
}

fn run_example(relative_path: &str) -> Result<String, String> {
    let source = example_source(relative_path)?;
    run_on_evaluator_stack(move || -> Result<String, String> {
        let program = parse_program(&source)?;
        let runnable = runnable_program(&program)?;
        eval_program(&runnable, &Environment::new())
            .map(|value| format!("{value:?}"))
            .map_err(|error| error.to_string())
    })
    .map_err(|error| error.to_string())?
}

/// Recursively collect every `.par` example as a manifest-relative path,
/// sorted for determinism. Shared by the execution and typed-AST harnesses.
fn example_rels() -> Vec<String> {
    fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read_dir examples") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                collect(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("par") {
                out.push(path);
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let examples_dir = root.join("examples");
    let mut files = Vec::new();
    collect(&examples_dir, &mut files);
    files.sort();

    files
        .iter()
        .map(|path| {
            let rel = path.strip_prefix(root).expect("strip manifest prefix");
            rel.to_string_lossy().replace('\\', "/")
        })
        .collect()
}

/// Every typed child of `node`, in source order.
fn typed_children(node: &TypedExpr) -> Vec<&TypedExpr> {
    use TypedExprKind as K;
    match &node.kind {
        K::Int(_) | K::Bool(_) | K::Char(_) | K::Float(_) | K::Var(..) => vec![],
        K::BinOp(_, l, r) | K::App(l, r) | K::Let(_, _, _, l, r) => vec![&**l, &**r],
        K::If(c, t, e) => vec![&**c, &**t, &**e],
        K::Fun(_, _, b)
        | K::Rec(_, b)
        | K::Neg(b)
        | K::TupleProj(b, _)
        | K::TypeAlias(_, _, b)
        | K::FieldAccess(b, _)
        | K::TypeDef { body: b, .. } => vec![&**b],
        K::Match(s, arms) => std::iter::once(&**s)
            .chain(arms.iter().map(|arm| &arm.body))
            .collect(),
        K::Tuple(elems) | K::Constructor(_, elems) => elems.iter().collect(),
        K::Record(fields) => fields.iter().map(|(_, e)| e).collect(),
    }
}

/// Check the local typing rule of a single fully-resolved node (children are
/// checked separately by `typed_rule_ok`). Only rules that genuinely hold on
/// resolved types are asserted.
fn node_rule_ok(node: &TypedExpr) -> Result<(), String> {
    use TypedExprKind as K;
    let ok = match &node.kind {
        K::BinOp(BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div, l, r) => {
            node.ty == l.ty && node.ty == r.ty
        }
        K::BinOp(..) => node.ty == Type::Bool,
        K::Neg(inner) => node.ty == inner.ty,
        K::If(c, t, e) => c.ty == Type::Bool && t.ty == node.ty && e.ty == node.ty,
        K::Let(.., b) | K::Rec(_, b) => node.ty == b.ty,
        K::Fun(_, _, b) => matches!(&node.ty, Type::Fun(_, bt) if **bt == b.ty),
        K::App(f, a) => f.ty == Type::Fun(Box::new(a.ty.clone()), Box::new(node.ty.clone())),
        K::Match(s, arms) => arms
            .iter()
            .all(|arm| arm.body.ty == node.ty && arm.pattern.ty == s.ty),
        K::Tuple(elems) => node.ty == Type::Tuple(elems.iter().map(|e| e.ty.clone()).collect()),
        K::TupleProj(t, i) => {
            !matches!(&t.ty, Type::Tuple(elems) if elems.get(*i).is_some_and(|e| *e != node.ty))
        }
        K::Record(fields) => {
            node.ty
                == Type::Record(
                    fields
                        .iter()
                        .map(|(n, e)| (n.clone(), e.ty.clone()))
                        .collect(),
                )
        }
        K::Int(_)
        | K::Bool(_)
        | K::Char(_)
        | K::Float(_)
        | K::Var(..)
        | K::TypeAlias(..)
        | K::FieldAccess(..)
        | K::TypeDef { .. }
        | K::Constructor(..) => true,
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "typed rule violated: ty={:?} kind={:?}",
            node.ty, node.kind
        ))
    }
}

/// Recursively verify a fully-resolved typed node against the inference rules
/// its type must satisfy. Recurses into every typed child before checking the
/// node itself. Returns `Err(description)` on the first violation.
fn typed_rule_ok(node: &TypedExpr) -> Result<(), String> {
    for child in typed_children(node) {
        typed_rule_ok(child)?;
    }
    node_rule_ok(node)
}

#[test]
fn every_example_typed_ast_is_consistent() {
    let rels = example_rels();

    let mut failures = Vec::new();
    for rel in &rels {
        let source = match example_source(rel) {
            Ok(s) => s,
            Err(e) => {
                failures.push(format!("{rel}: {e}"));
                continue;
            }
        };
        let outcome = run_on_evaluator_stack(move || -> Result<(), String> {
            let program = parse_program(&source)?;
            let plain = typecheck_program(&program).map_err(|e| e.to_string())?;
            let typed = typecheck_program_typed(&program).map_err(|e| e.to_string())?;
            if typed.ty != plain {
                return Err(format!(
                    "program ty mismatch: {:?} vs {:?}",
                    typed.ty, plain
                ));
            }
            for decl in &typed.decls {
                if let TypedDecl::Let { value, .. } = decl {
                    typed_rule_ok(value)?;
                }
            }
            if let Some(body) = &typed.body {
                typed_rule_ok(body)?;
            }
            Ok(())
        })
        .map_err(|e| e.to_string());
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(e)) | Err(e) => failures.push(format!("{rel}: {e}")),
        }
    }
    assert!(
        failures.is_empty(),
        "typed AST inconsistencies:\n{}",
        failures.join("\n")
    );
}

#[test]
fn every_example_typed_dump_renders() {
    let rels = example_rels();

    let mut failures = Vec::new();
    for rel in &rels {
        let source = match example_source(rel) {
            Ok(s) => s,
            Err(e) => {
                failures.push(format!("{rel}: {e}"));
                continue;
            }
        };
        let outcome = run_on_evaluator_stack(move || -> Result<(), String> {
            let program = parse_program(&source)?;
            let typed = parlang::typecheck_program_typed(&program).map_err(|e| e.to_string())?;
            let text = parlang::typed_program_to_text(&typed);
            if !text.starts_with(&format!("Program : {}\n", typed.ty)) {
                return Err(format!("text missing header: {text}"));
            }
            if !text.ends_with('\n') {
                return Err("text missing trailing newline".to_string());
            }
            let dot = parlang::typed_program_to_dot(&typed);
            if !dot.starts_with("digraph TypedAST {\n") {
                return Err("dot missing header".to_string());
            }
            if !dot.ends_with("}\n") {
                return Err("dot missing footer".to_string());
            }
            Ok(())
        })
        .map_err(|e| e.to_string());
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(e)) | Err(e) => failures.push(format!("{rel}: {e}")),
        }
    }

    assert!(
        failures.is_empty(),
        "typed dump failed for examples:\n{}",
        failures.join("\n")
    );
}

#[test]
fn executes_stdlib_example() {
    assert_eq!(run_example("examples/stdlib.par"), Ok("Int(0)".to_string()));
}

#[test]
fn executes_qualified_example() {
    assert_eq!(
        run_example("examples/qualified.par"),
        Ok("Int(42)".to_string())
    );
}

#[test]
fn executes_use_stdlib_example() {
    assert_eq!(
        run_example("examples/use_stdlib.par"),
        Ok("Int(30)".to_string())
    );
}

#[test]
fn executes_map_example() {
    assert_eq!(
        run_example("examples/stdlib/map.par"),
        Ok("Int(146)".to_string())
    );
}

#[test]
fn executes_classes_example() {
    assert_eq!(
        run_example("examples/classes.par"),
        Ok("Int(10111)".to_string())
    );
}

#[test]
fn executes_monad_example() {
    assert_eq!(
        run_example("examples/monad.par"),
        Ok("Int(337452)".to_string())
    );
}

#[test]
fn monad_example_runs_on_core() {
    assert_eq!(
        example_core_output("examples/monad.par"),
        Ok("337452\n".to_string())
    );
}

#[test]
fn executes_do_notation_example() {
    assert_eq!(
        run_example("examples/do_notation.par"),
        Ok("Int(42790)".to_string())
    );
}

#[test]
fn do_notation_example_runs_on_core() {
    assert_eq!(
        example_core_output("examples/do_notation.par"),
        Ok("42790\n".to_string())
    );
}

#[test]
fn executes_monad_from_scratch_example() {
    assert_eq!(
        run_example("examples/monad_from_scratch.par"),
        Ok("Int(1123027309)".to_string())
    );
}

#[test]
fn monad_from_scratch_example_runs_on_core() {
    assert_eq!(
        example_core_output("examples/monad_from_scratch.par"),
        Ok("1123027309\n".to_string())
    );
}

#[test]
fn executes_use_map_example() {
    assert_eq!(
        run_example("examples/use_map.par"),
        Ok("Int(90948)".to_string())
    );
}

#[test]
fn use_map_example_runs_on_core() {
    assert_eq!(
        example_core_output("examples/use_map.par"),
        Ok("90948\n".to_string())
    );
}

/// A larger std `map.par` check: 1000 ascending inserts, then deleting every
/// even key, with tail-recursive loops. Its value is the sum of the odd keys.
const STD_MAP_STRESS: &str = r#"import qualified "map.par" as Map;
let build = rec go -> fun i -> fun n -> fun m -> if i > n then m else go (i + 1) n (Map.insert i (i * 10) m);
let dropEvens = rec go -> fun i -> fun n -> fun m -> if i > n then m else go (i + 2) n (Map.delete i m);
let full = build 1 1000 Map.empty;
let odds = dropEvens 2 1000 full;
let sumKeys = Map.foldrWithKey (fun k -> fun v -> fun acc -> k + acc) 0 odds;
if Map.valid full then (if Map.valid odds then (if Map.size full == 1000 then (if Map.size odds == 500 then sumKeys else 0 - 4) else 0 - 3) else 0 - 2) else 0 - 1
"#;

#[test]
fn std_map_stays_valid_after_many_inserts_and_deletes() {
    let surface = run_on_evaluator_stack(|| -> Result<String, String> {
        let program = parse_program(STD_MAP_STRESS)?;
        let runnable = runnable_program(&program)?;
        eval_program(&runnable, &Environment::new())
            .map(|value| format!("{value:?}"))
            .map_err(|error| error.to_string())
    })
    .map_err(|error| error.to_string());
    assert_eq!(surface, Ok(Ok("Int(250000)".to_string())));

    let core = run_on_evaluator_stack(|| -> Result<String, String> {
        let program = parse_program(STD_MAP_STRESS)?;
        parlang::pipeline::run_core(&program)
    })
    .map_err(|error| error.to_string());
    assert_eq!(core, Ok(Ok("250000\n".to_string())));
}

#[test]
fn executes_ord_example() {
    assert_eq!(
        run_example("examples/ord.par"),
        Ok("Int(11197)".to_string())
    );
}

#[test]
fn executes_operators_example() {
    assert_eq!(
        run_example("examples/operators.par"),
        Ok("Int(256644)".to_string())
    );
}

/// A program using composition: `infixr 9` grouping and both sections.
const COMPOSITION_SOURCE: &str = "let inc = fun x -> x + 1;\nlet dbl = fun x -> x * 2;\nlet h = inc . dbl . inc;\nlet k = (. inc) dbl;\nlet m = (dbl . ) inc;\nh 3 * 1000 + k 3 * 10 + m 1";

/// A `let`-bound composition used at `Int` and at `Bool`.
const POLYMORPHIC_COMPOSITION_SOURCE: &str = "let both = (fun a -> a) . (fun b -> b);\nlet p = both 1;\nlet q = both true;\nif q then p else 0";

/// A composition whose inner result `Char` meets an outer `Bool` parameter.
const ILL_TYPED_COMPOSITION_SOURCE: &str =
    "let bad = (fun b -> if b then 1 else 0) . (fun c -> 'x');\nbad 0";

/// Evaluate `source` on the surface evaluator, rendering the value with `Debug`.
fn run_source_on_surface(source: &'static str) -> Result<String, String> {
    run_on_evaluator_stack(move || -> Result<String, String> {
        let program = parse_program(source)?;
        let runnable = runnable_program(&program)?;
        eval_program(&runnable, &Environment::new())
            .map(|value| format!("{value:?}"))
            .map_err(|error| error.to_string())
    })
    .map_err(|error| error.to_string())?
}

/// Evaluate `source` through the Core pipeline and return the rendered result.
fn run_source_on_core(source: &'static str) -> Result<String, String> {
    run_on_evaluator_stack(move || -> Result<String, String> {
        let program = parse_program(source)?;
        parlang::pipeline::run_core(&program)
    })
    .map_err(|error| error.to_string())?
}

#[test]
fn composition_agrees_on_both_evaluators() {
    assert_eq!(
        run_source_on_surface(COMPOSITION_SOURCE),
        Ok("Int(9084)".to_string())
    );
    assert_eq!(
        run_source_on_core(COMPOSITION_SOURCE),
        Ok("9084\n".to_string())
    );
}

#[test]
fn let_bound_composition_is_polymorphic() {
    assert_eq!(
        run_source_on_surface(POLYMORPHIC_COMPOSITION_SOURCE),
        Ok("Int(1)".to_string())
    );
    assert_eq!(
        run_source_on_core(POLYMORPHIC_COMPOSITION_SOURCE),
        Ok("1\n".to_string())
    );
}

#[test]
fn type_error_inside_composition_names_types_only() {
    let err = run_source_on_surface(ILL_TYPED_COMPOSITION_SOURCE).expect_err("ill-typed");
    assert!(err.contains("Cannot unify types"), "{err}");
    assert!(!err.contains("$compose"), "{err}");
}

#[test]
fn operators_example_runs_on_core() {
    assert_eq!(
        example_core_output("examples/operators.par"),
        Ok("256644\n".to_string())
    );
}

#[test]
fn ord_example_runs_on_core() {
    assert_eq!(
        example_core_output("examples/ord.par"),
        Ok("11197\n".to_string())
    );
}

#[test]
fn classes_example_runs_on_core() {
    assert_eq!(
        example_core_output("examples/classes.par"),
        Ok("10111\n".to_string())
    );
}

#[test]
fn executes_deriving_example() {
    assert_eq!(
        run_example("examples/deriving.par"),
        Ok("Int(111111)".to_string())
    );
}

#[test]
fn deriving_example_runs_on_core() {
    assert_eq!(
        example_core_output("examples/deriving.par"),
        Ok("111111\n".to_string())
    );
}

/// The parsed `relative_path` example and the program
/// `parlang::pipeline::surface_program` selects for it.
fn example_surface_programs(
    relative_path: &str,
) -> Result<(parlang::Program, parlang::Program), String> {
    let source = example_source(relative_path)?;
    let program = parse_program(&source)?;
    let mut env = parlang::TypeEnv::new();
    let typed = parlang::typecheck_program_typed_with_env(&program, &mut env)
        .map_err(|error| error.to_string())?;
    let runnable = parlang::pipeline::surface_program(&program, &typed, &env)?;
    Ok((program, runnable))
}

/// Evaluate `relative_path` both directly and through the dictionary
/// translation `surface_program` selects, comparing the resulting `Value`s
/// structurally (not their `Debug` text, whose field order is
/// `HashMap`-dependent and may legitimately differ between the two runs).
/// A class program has no direct run, because the evaluator rejects `class`
/// and `instance` declarations. It agrees trivially here and is checked
/// against Core by `every_example_agrees_on_core`.
fn example_agrees_via_dictionaries(relative_path: &str) -> Result<bool, String> {
    let rel = relative_path.to_string();
    run_on_evaluator_stack(move || -> Result<bool, String> {
        let source = example_source(&rel)?;
        let program = parse_program(&source)?;
        let mut env = parlang::TypeEnv::new();
        let typed = parlang::typecheck_program_typed_with_env(&program, &mut env)
            .map_err(|error| error.to_string())?;
        if parlang::typed_ast::is_class_program(&typed) {
            return Ok(true);
        }
        let direct =
            eval_program(&program, &Environment::new()).map_err(|error| error.to_string())?;
        let runnable = parlang::pipeline::surface_program(&program, &typed, &env)?;
        let translated =
            eval_program(&runnable, &Environment::new()).map_err(|error| error.to_string())?;

        Ok(direct == translated)
    })
    .map_err(|error| error.to_string())?
}

#[test]
fn every_example_agrees_through_dictionary_translation() {
    let mut failures = Vec::new();
    for rel in &example_rels() {
        match example_agrees_via_dictionaries(rel) {
            Ok(true) => {}
            Ok(false) => failures.push(format!("{rel}: values disagree")),
            Err(error) => failures.push(format!("{rel}: {error}")),
        }
    }
    assert!(
        failures.is_empty(),
        "dictionary translation changed results:\n{}",
        failures.join("\n")
    );
}

#[test]
fn map_example_runs_its_erased_translation() {
    let outcome = run_on_evaluator_stack(|| {
        example_surface_programs("examples/stdlib/map.par")
            .map(|(program, runnable)| runnable != program)
    })
    .map_err(|error| error.to_string());
    assert_eq!(outcome, Ok(Ok(true)));
}

#[test]
fn executes_treemap_example() {
    assert_eq!(
        run_example("examples/stdlib/treemap.par"),
        Ok("Int(400)".to_string())
    );
}

#[test]
fn executes_use_strings_example() {
    // The trailing value is a char-list representation of "Hello, World!".
    assert!(run_example("examples/use_strings.par").is_ok());
}

#[test]
fn executes_use_recursion_example() {
    assert!(run_example("examples/use_recursion.par").is_ok());
}

/// The surface value of a string literal: a `Cons`/`Nil` list of chars.
fn surface_string(text: &str) -> Value {
    text.chars()
        .rev()
        .fold(Value::variant("Nil", vec![]), |tail, ch| {
            Value::variant("Cons", vec![Value::Char(ch), tail])
        })
}

/// Expected surface value of `examples/records.par`.
fn expected_records() -> Value {
    Value::record(HashMap::from([
        ("dist".to_string(), Value::Int(7)),
        ("first".to_string(), Value::Int(4)),
        ("label".to_string(), surface_string("ada")),
        ("packed".to_string(), Value::Int(43)),
        ("size".to_string(), Value::Int(39)),
    ]))
}

/// Expected surface value of `examples/mvp.par`.
fn expected_mvp() -> Value {
    surface_string("aglnpr")
}

/// Run an example on the surface evaluator and compare its final value with
/// `expected()`. The surface `Value` is not `Send`, so the expected value is
/// built and compared inside the worker and only `String`s cross the thread
/// boundary.
fn example_value_matches(relative_path: &str, expected: fn() -> Value) -> Result<(), String> {
    let source = example_source(relative_path)?;
    run_on_evaluator_stack(move || -> Result<(), String> {
        let program = parse_program(&source)?;
        let runnable = runnable_program(&program)?;
        let actual =
            eval_program(&runnable, &Environment::new()).map_err(|error| error.to_string())?;
        let expected = expected();
        if actual == expected {
            Ok(())
        } else {
            Err(format!("{actual:?} != {expected:?}"))
        }
    })
    .map_err(|error| error.to_string())?
}

/// Run an example through the Core pipeline and return the rendered result.
fn example_core_output(relative_path: &str) -> Result<String, String> {
    let source = example_source(relative_path)?;
    run_on_evaluator_stack(move || -> Result<String, String> {
        let program = parse_program(&source)?;
        parlang::pipeline::run_core(&program)
    })
    .map_err(|error| error.to_string())?
}

#[test]
fn executes_records_example() {
    assert_eq!(
        example_value_matches("examples/records.par", expected_records),
        Ok(())
    );
}

#[test]
fn records_example_runs_on_core() {
    assert_eq!(
        example_core_output("examples/records.par"),
        Ok("{dist: 7, first: 4, label: \"ada\", packed: 43, size: 39}\n".to_string())
    );
}

#[test]
fn executes_mvp_example() {
    assert_eq!(
        example_value_matches("examples/mvp.par", expected_mvp),
        Ok(())
    );
}

#[test]
fn mvp_example_runs_on_core() {
    assert_eq!(
        example_core_output("examples/mvp.par"),
        Ok("\"aglnpr\"\n".to_string())
    );
}

#[test]
fn hkt_example_runs_on_core() {
    let output = example_core_output("examples/hkt.par");
    assert_eq!(output, Ok("Some 1\n".to_string()));
}

#[test]
fn every_example_typechecks_and_runs() {
    let rels = example_rels();

    assert!(
        rels.iter().any(|r| r == "examples/tuples.par"),
        "walk did not find examples/tuples.par"
    );
    assert!(
        rels.iter().any(|r| r == "examples/pattern_matching.par"),
        "walk did not find examples/pattern_matching.par"
    );

    let mut failures = Vec::new();
    for rel in &rels {
        if let Err(error) = run_example(rel) {
            failures.push(format!("{rel}: {error}"));
        }
    }

    assert!(
        failures.is_empty(),
        "examples failed to typecheck/run:\n{}",
        failures.join("\n")
    );
}

/// Examples that Core elaboration rejects on purpose, paired with a substring
/// the elaboration error must contain. Every other example must elaborate,
/// run on Core, and agree with the surface evaluator.
const EXPECTED_CORE_REJECTIONS: &[(&str, &str)] = &[];

/// The Core data-type and constructor name of a tuple with `arity` elements:
/// an opening parenthesis, `arity - 1` commas, and a closing parenthesis.
fn tuple_con_name(arity: usize) -> String {
    format!("({})", ",".repeat(arity.saturating_sub(1)))
}

/// The Core data-type and constructor name of a closed record whose field
/// names are given in `sorted_keys` (already sorted).
fn record_con_name(sorted_keys: &[&str]) -> String {
    format!("{{{}}}", sorted_keys.join(","))
}

/// Pairwise structural agreement of two value sequences of equal length.
fn all_agree(surface: &[&Value], core: &[CoreValue]) -> bool {
    surface.len() == core.len()
        && surface
            .iter()
            .zip(core)
            .all(|(left, right)| values_agree(left, right))
}

/// Structural agreement between a surface `Value` and a Core `CoreValue`
/// under the slice-7 encodings: the empty tuple is Core `Unit`, tuples are
/// constructors named by `tuple_con_name`, closed records are constructors
/// named by `record_con_name` with fields in sorted-name order, and user
/// constructors keep their names. Closures agree with closures without being
/// inspected.
fn values_agree(surface: &Value, core: &CoreValue) -> bool {
    match (surface, core) {
        (Value::Int(left), CoreValue::Int(right)) => left == right,
        (Value::Bool(left), CoreValue::Bool(right)) => left == right,
        (Value::Char(left), CoreValue::Char(right)) => left == right,
        (Value::Float(left), CoreValue::Float(right)) => {
            left.total_cmp(right).is_eq() || (left.is_nan() && right.is_nan())
        }
        (Value::Tuple(items), CoreValue::Unit) => items.is_empty(),
        (Value::Tuple(items), CoreValue::Con(name, fields)) => {
            let refs: Vec<&Value> = items.iter().collect();
            items.len() >= 2 && *name == tuple_con_name(items.len()) && all_agree(&refs, fields)
        }
        (Value::Record(map), CoreValue::Con(name, fields)) => {
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort_unstable();
            let refs: Vec<&Value> = keys.iter().map(|key| &map[*key]).collect();
            *name == record_con_name(&keys) && all_agree(&refs, fields)
        }
        (Value::Variant(tag, items), CoreValue::Con(name, fields)) => {
            let refs: Vec<&Value> = items.iter().collect();
            tag == name && all_agree(&refs, fields)
        }
        (
            Value::Closure(..) | Value::RecClosure(..) | Value::PeeledClosure(..),
            CoreValue::Closure(_) | CoreValue::RecClosure(_),
        ) => true,
        _ => false,
    }
}

/// How one example fared on the surface evaluator versus Core. Carries only
/// `String` payloads so it can cross the evaluator-stack thread boundary.
enum CoreOutcome {
    /// Elaborated, ran on Core, and agreed with the surface value.
    Agrees,
    /// Elaborated and ran on Core, but the values disagree.
    Disagrees(String),
    /// Elaboration rejected the program with this error.
    Rejected(String),
}

/// Parse, typecheck and evaluate `source` on the surface, then elaborate it
/// to Core and evaluate the Core term in the Core prelude environment. Both
/// values are compared and dropped inside the worker; only a `CoreOutcome`
/// or a `String` error is returned.
fn core_outcome(source: String) -> Result<CoreOutcome, String> {
    run_on_evaluator_stack(move || -> Result<CoreOutcome, String> {
        let program = parse_program(&source)?;
        let runnable = runnable_program(&program)?;
        let surface =
            eval_program(&runnable, &Environment::new()).map_err(|error| error.to_string())?;
        let elaborated = match parlang::pipeline::core_of_program(&program) {
            Ok(elaborated) => elaborated,
            Err(error) => return Ok(CoreOutcome::Rejected(error)),
        };
        let env = parlang_core::prelude().map_err(|error| error.to_string())?;
        let core = parlang_core::eval(&elaborated.term, &env)
            .map_err(|error| format!("Core evaluation failed: {error:?}"))?;
        if values_agree(&surface, &core) {
            Ok(CoreOutcome::Agrees)
        } else {
            Ok(CoreOutcome::Disagrees(format!(
                "surface {surface:?} vs Core {core:?}"
            )))
        }
    })
    .map_err(|error| error.to_string())?
}

/// Classify one example's outcome against `EXPECTED_CORE_REJECTIONS`,
/// returning a failure description when it violates the oracle.
fn core_failure(rel: &str, outcome: Result<CoreOutcome, String>) -> Option<String> {
    let expected = EXPECTED_CORE_REJECTIONS
        .iter()
        .find(|(path, _)| *path == rel)
        .map(|(_, needle)| *needle);
    match (outcome, expected) {
        (Err(error), _) => Some(format!("{rel}: {error}")),
        (Ok(CoreOutcome::Agrees), None) => None,
        (Ok(CoreOutcome::Agrees), Some(_)) => Some(format!(
            "{rel}: listed in EXPECTED_CORE_REJECTIONS but elaborated and agreed (stale entry)"
        )),
        (Ok(CoreOutcome::Disagrees(detail)), _) => {
            Some(format!("{rel}: surface and Core disagree: {detail}"))
        }
        (Ok(CoreOutcome::Rejected(error)), None) => {
            Some(format!("{rel}: unexpected elaboration error: {error}"))
        }
        (Ok(CoreOutcome::Rejected(error)), Some(needle)) => (!error.contains(needle))
            .then(|| format!("{rel}: elaboration error lacks {needle:?}: {error}")),
    }
}

/// One `parlang` fenced block of a Markdown file: the file name, the first
/// body line (the block's key) and the body lines without the fences.
struct DocBlock {
    file: String,
    first_line: String,
    body: Vec<String>,
}

/// Transcript-style `parlang` listings that carry `-- prints:` comments on
/// lines other than the last, keyed by (file name, first body line). These
/// are not whole-file programs and are not run.
const DOC_CLAIM_SKIPS: &[(&str, &str)] = &[(
    "CLI_AND_REPL.md",
    "show 42                       -- prints: \"42\"",
)];

/// Lower bound on the number of doc claims checked, so a broken scan cannot
/// pass vacuously. New claims only raise the count.
const MIN_DOC_CLAIMS: usize = 76;

/// `README.md` followed by every `docs/*.md` file (non-recursive, sorted).
fn doc_files() -> Result<Vec<PathBuf>, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files: Vec<PathBuf> = fs::read_dir(root.join("docs"))
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    files.sort();
    files.insert(0, root.join("README.md"));
    Ok(files)
}

/// The fenced blocks of `text` opened by a line that is exactly
/// `` ```parlang `` and closed by a line that is exactly `` ``` ``.
fn parlang_blocks(file: &str, text: &str) -> Vec<DocBlock> {
    let mut blocks = Vec::new();
    let mut open: Option<Vec<String>> = None;
    for line in text.lines() {
        match open.take() {
            None => {
                if line == "```parlang" {
                    open = Some(Vec::new());
                }
            }
            Some(body) if line == "```" => blocks.push(DocBlock {
                file: file.to_string(),
                first_line: body.first().cloned().unwrap_or_default(),
                body,
            }),
            Some(mut body) => {
                body.push(line.to_string());
                open = Some(body);
            }
        }
    }
    blocks
}

/// The claimed value `V` when the last non-empty line of `block`, trimmed at
/// the start, starts with `-- prints: `; `V` has trailing whitespace trimmed.
fn claim_value(block: &DocBlock) -> Option<String> {
    let last = block
        .body
        .iter()
        .rev()
        .find(|line| !line.trim().is_empty())?;
    last.trim_start()
        .strip_prefix("-- prints: ")
        .map(|value| value.trim_end().to_string())
}

/// Run `source` as file mode does on the surface evaluator: link imports,
/// `prepare_surface`, evaluate, render the show text plus a newline.
fn doc_surface_output(source: String) -> Result<String, String> {
    run_on_evaluator_stack(move || -> Result<String, String> {
        let program = parse_program(&source)?;
        let (runnable, shown) = parlang::pipeline::prepare_surface(&program)?;
        let value = parlang::eval_program_with_fuel(&runnable, &Environment::new(), None)
            .map_err(|error| format!("Error: {error}"))?;
        let text = parlang::output::surface_output(&value, &shown)?;
        Ok(format!("{text}\n"))
    })
    .map_err(|error| error.to_string())?
}

/// Run `source` as `--core` file mode does: link imports, then `run_core`.
fn doc_core_output(source: String) -> Result<String, String> {
    run_on_evaluator_stack(move || -> Result<String, String> {
        let program = parse_program(&source)?;
        parlang::pipeline::run_core(&program)
    })
    .map_err(|error| error.to_string())?
}

/// Mismatches of `block` against `expected` on both evaluators.
fn doc_claim_failures(block: &DocBlock, expected: &str) -> Vec<String> {
    let source = block.body.join("\n");
    let runs = [
        ("surface", doc_surface_output(source.clone())),
        ("core", doc_core_output(source)),
    ];
    runs.into_iter()
        .filter_map(|(evaluator, outcome)| match outcome {
            Ok(actual) if actual == expected => None,
            Ok(actual) => Some(format!(
                "{}: {:?} [{evaluator}]: expected {expected:?}, got {actual:?}",
                block.file, block.first_line
            )),
            Err(error) => Some(format!(
                "{}: {:?} [{evaluator}]: expected {expected:?}, got error {error}",
                block.file, block.first_line
            )),
        })
        .collect()
}

/// Every `-- prints:` claim in `README.md` and `docs/*.md` holds on both
/// evaluators.
///
/// Extraction rule: scan `README.md` and every `docs/*.md` (non-recursive,
/// sorted) for blocks opened by a line that is exactly `` ```parlang `` and
/// closed by `` ``` ``. A block is a claim when its last non-empty line,
/// trimmed at the start, starts with `-- prints: `; the expected stdout is
/// the rest of that line, trailing whitespace trimmed, plus a newline. The
/// whole block is the program (imports resolve against `examples`). A block
/// with `-- prints:` anywhere else must be in `DOC_CLAIM_SKIPS`; a skip
/// entry matching no block fails, and at least `MIN_DOC_CLAIMS` claims must
/// be checked. A failing claim is fixed in the doc, never here.
#[test]
fn every_doc_prints_claim_holds_on_both_evaluators() {
    let files = doc_files().expect("docs directory is readable");
    let mut failures: Vec<String> = Vec::new();
    let mut used_skips = vec![false; DOC_CLAIM_SKIPS.len()];
    let mut checked = 0_usize;
    for path in &files {
        let text = fs::read_to_string(path).expect("doc file is readable");
        let file = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        for block in parlang_blocks(&file, &text) {
            let skip = DOC_CLAIM_SKIPS
                .iter()
                .position(|(name, first)| *name == block.file && *first == block.first_line);
            if let Some(index) = skip {
                used_skips[index] = true;
                continue;
            }
            let mentions = block
                .body
                .iter()
                .filter(|line| line.contains("-- prints:"))
                .count();
            match claim_value(&block) {
                Some(value) if mentions == 1 => {
                    checked += 1;
                    failures.extend(doc_claim_failures(&block, &format!("{value}\n")));
                }
                None if mentions == 0 => {}
                _ => failures.push(format!(
                    "{}: {:?}: '-- prints:' not only on the last line; fix the listing or add it to DOC_CLAIM_SKIPS",
                    block.file, block.first_line
                )),
            }
        }
    }
    for (used, (name, first)) in used_skips.iter().zip(DOC_CLAIM_SKIPS) {
        if !*used {
            failures.push(format!("{name}: {first:?}: stale DOC_CLAIM_SKIPS entry"));
        }
    }
    assert!(
        failures.is_empty(),
        "doc '-- prints:' claim failures:\n{}",
        failures.join("\n")
    );
    assert!(
        checked >= MIN_DOC_CLAIMS,
        "only {checked} doc claims checked, expected at least {MIN_DOC_CLAIMS}"
    );
}

#[test]
fn every_example_agrees_on_core() {
    let rels = example_rels();

    let mut failures: Vec<String> = EXPECTED_CORE_REJECTIONS
        .iter()
        .filter(|(path, _)| !rels.iter().any(|rel| rel.as_str() == *path))
        .map(|(path, _)| format!("{path}: listed in EXPECTED_CORE_REJECTIONS but not found"))
        .collect();
    for rel in &rels {
        let outcome = example_source(rel).and_then(core_outcome);
        if let Some(failure) = core_failure(rel, outcome) {
            failures.push(failure);
        }
    }

    assert!(
        failures.is_empty(),
        "surface/Core differential failures:\n{}",
        failures.join("\n")
    );
}
