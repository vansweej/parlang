/// Tests for integer overflow handling and edge cases
/// These tests verify that arithmetic operations properly detect and report overflow conditions
use parlang::{
    eval, parse_expr as parse, run_on_evaluator_stack, typecheck, Environment, EvalError, Value,
};

fn parse_and_eval(input: &str) -> Result<Value, String> {
    let expr = parse(input)?;
    eval(&expr, &Environment::new()).map_err(|e| e.to_string())
}

// ============================================================================
// INTEGER OVERFLOW TESTS - Addition
// ============================================================================

#[test]
fn test_arithmetic_add_max_int_overflow() {
    // i64::MAX + 1 should overflow
    let code = "9223372036854775807 + 1";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

#[test]
fn test_arithmetic_add_near_max_no_overflow() {
    // Should work without overflow
    let code = "9223372036854775806 + 1";
    let result = parse_and_eval(code);
    assert_eq!(result, Ok(Value::Int(9_223_372_036_854_775_807)));
}

#[test]
fn test_arithmetic_add_negative_overflow() {
    // Large negative numbers addition
    let code = "-9223372036854775807 + -2";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

// ============================================================================
// INTEGER OVERFLOW TESTS - Subtraction
// ============================================================================

#[test]
fn test_arithmetic_sub_min_int_underflow() {
    // i64::MIN - 1 should underflow
    // Since i64::MIN can't be a literal, we compute it first
    let code = "(-9223372036854775807 - 1) - 1";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

#[test]
fn test_arithmetic_sub_max_from_min() {
    // Subtracting positive from negative near boundary
    let code = "-9223372036854775807 - 2";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

#[test]
fn test_arithmetic_sub_near_min_no_overflow() {
    // Should work without overflow
    let code = "-9223372036854775807 - 1";
    let result = parse_and_eval(code);
    assert_eq!(result, Ok(Value::Int(-9_223_372_036_854_775_808)));
}

// ============================================================================
// INTEGER OVERFLOW TESTS - Multiplication
// ============================================================================

#[test]
fn test_arithmetic_mul_max_int_overflow() {
    // i64::MAX * 2 should overflow
    let code = "9223372036854775807 * 2";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

#[test]
fn test_arithmetic_mul_large_numbers_overflow() {
    // Large numbers multiplication
    let code = "1000000000000 * 10000000000";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

#[test]
fn test_arithmetic_mul_negative_overflow() {
    // Negative overflow
    let code = "-9223372036854775807 * 2";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

#[test]
fn test_arithmetic_mul_no_overflow() {
    // Should work without overflow
    let code = "1000000 * 1000000";
    let result = parse_and_eval(code);
    assert_eq!(result, Ok(Value::Int(1_000_000_000_000)));
}

// ============================================================================
// INTEGER OVERFLOW TESTS - Division
// ============================================================================

#[test]
fn test_arithmetic_div_by_zero() {
    // Division by zero should be caught
    let code = "42 / 0";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("zero") || err.contains("Division by zero")
    });
}

#[test]
fn test_arithmetic_div_min_by_negative_one() {
    // Special case: i64::MIN / -1 overflows
    // Since i64::MIN can't be a literal, we compute it first
    let code = "(-9223372036854775807 - 1) / -1";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

#[test]
fn test_arithmetic_div_normal() {
    // Normal division should work
    let code = "100 / 5";
    let result = parse_and_eval(code);
    assert_eq!(result, Ok(Value::Int(20)));
}

// ============================================================================
// OVERFLOW IN COMPLEX EXPRESSIONS
// ============================================================================

#[test]
fn test_arithmetic_overflow_in_if_condition() {
    // Overflow during condition evaluation
    let code = "if 9223372036854775807 + 1 > 0 then 1 else 0";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

#[test]
fn test_arithmetic_overflow_in_let_binding() {
    // Overflow in let binding
    let code = "let x = 9223372036854775807 + 1 in x";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

#[test]
fn test_arithmetic_overflow_in_function_application() {
    // Overflow in function argument
    let code = "(fun x -> x + 1) 9223372036854775807";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

#[test]
fn test_arithmetic_overflow_in_recursive_function() {
    let code = r"
        let factorial = rec fact -> fun n ->
            if n == 0 then 1 else n * fact (n - 1)
        in factorial 100
    ";
    let result = run_on_evaluator_stack(move || {
        let result = parse(code).and_then(|expr| {
            typecheck(&expr).map_err(|error| error.to_string())?;
            eval(&expr, &Environment::new()).map_err(|error| error.to_string())
        });
        match result {
            Err(error) => Err(error),
            Ok(value) => Ok(format!("{value:?}")),
        }
    })
    .expect("the evaluator worker must start and not panic");

    // Overflow is currently a `TypeError` string, not a distinct `EvalError::ArithmeticOverflow`.
    assert!(
        matches!(&result, Err(error) if error.contains("overflow")),
        "expected an overflow error, got: {result:?}"
    );
}

#[test]
fn non_tail_recursion_obeys_the_policy_limit_on_the_evaluator_stack() {
    // A depth-4_000 worker commits about 117 MiB at the 30,608 B per increment recorded on
    // 2026-08-20; the figure is not asserted, but its measurement procedure is reproduced by
    // measures_stack_bytes_per_eval_depth_increment_in_test_profile. The deep commit is
    // confined to this test; the only other worker in this file recurses only about 21 levels
    // before `factorial` overflows an `i64`.
    let completes_below_limit = run_on_evaluator_stack(|| {
        let expr = parse("(rec f -> fun n -> if n == 0 then 0 else 1 + f (n - 1)) 500")
            .expect("the below-limit recursive expression must parse");
        typecheck(&expr).expect("the below-limit recursive expression must typecheck");
        matches!(eval(&expr, &Environment::new()), Ok(Value::Int(500)))
    })
    .expect("the evaluator worker must start and not panic");
    assert!(completes_below_limit);

    let reaches_limit = run_on_evaluator_stack(|| {
        let expr = parse("(rec f -> fun n -> if n == 0 then 0 else 1 + f (n - 1)) 4500")
            .expect("the over-limit recursive expression must parse");
        typecheck(&expr).expect("the over-limit recursive expression must typecheck");
        matches!(
            eval(&expr, &Environment::new()),
            Err(EvalError::RecursionLimit)
        )
    })
    .expect("the evaluator worker must start and not panic");
    assert!(reaches_limit);
}

#[test]
fn test_arithmetic_chained_operations_overflow() {
    // Chain of operations leading to overflow
    // Need actual overflow: 1000000000 * 1000000000 = 1000000000000000000 (fits in i64)
    let code = "9223372036854775807 + 1 * 1";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    assert!({
        let err = result.unwrap_err();
        err.contains("overflow") || err.contains("Integer overflow")
    });
}

// ============================================================================
// PARSER OVERFLOW TESTS - Number parsing
// ============================================================================

#[test]
fn test_parse_number_exceeds_i64_max() {
    // Number literal too large to fit in i64
    // Very large numbers are parsed but produce "Unexpected input" error
    let code = "99999999999999999999999999999";
    let result = parse(code);
    assert!(result.is_err());
    // Just verify it fails - the exact error message may vary
}

#[test]
fn test_parse_negative_number_exceeds_i64_min() {
    // Negative number too small to fit in i64
    let code = "-99999999999999999999999999999";
    let result = parse(code);
    assert!(result.is_err());
    // Just verify it fails - the exact error message may vary
}

#[test]
fn test_parse_i64_max_literal() {
    // i64::MAX should parse correctly
    let code = "9223372036854775807";
    let result = parse_and_eval(code);
    assert_eq!(result, Ok(Value::Int(9_223_372_036_854_775_807)));
}

#[test]
fn test_parse_i64_min_literal() {
    // i64::MIN cannot be parsed as a literal because it's parsed as -(9223372036854775808)
    // and 9223372036854775808 exceeds i64::MAX (known limitation)
    let code = "-9223372036854775808";
    let result = parse(code);
    assert!(result.is_err());
}

#[test]
fn test_parse_i64_min_via_expression() {
    // i64::MIN can be computed via expression
    let code = "-9223372036854775807 - 1";
    let result = parse_and_eval(code);
    assert_eq!(result, Ok(Value::Int(-9_223_372_036_854_775_808)));
}

/// Builds a long runtime list tail-recursively and counts it.
const LONG_LIST_SRC: &str = "data List a = Nil | Cons a (List a);\nlet build = rec b -> fun acc -> fun k -> if k == 0 then acc else b (Cons 1 acc) (k - 1);\nlet len = rec l -> fun acc -> fun xs -> (match xs with | Nil -> acc | Cons _ t -> l (acc + 1) t);\nlet xs = build Nil 300000;\nlen 0 xs";

#[test]
fn long_runtime_list_is_counted_and_dropped_on_both_evaluators() {
    let outputs = run_on_evaluator_stack(|| {
        let program = parlang::parse_program(LONG_LIST_SRC)?;
        let (runnable, shown) = parlang::pipeline::prepare_surface(&program)?;
        let value = parlang::eval::eval_program(&runnable, &Environment::new())
            .map_err(|error| error.to_string())?;
        let surface = parlang::output::surface_output(&value, &shown)?;
        let core = parlang::pipeline::run_core(&program)?;
        Ok::<(String, String), String>((surface, core))
    })
    .expect("the evaluator worker runs");
    let (surface, core) = outputs.expect("both evaluators run the long list");
    assert_eq!(surface.trim_end(), "300000");
    assert_eq!(core.trim_end(), "300000");
}

// ============================================================================
// TUPLE PROJECTION OVERFLOW TESTS
// ============================================================================

#[test]
fn test_tuple_projection_index_overflow() {
    // Very large index that might overflow usize on 32-bit systems
    // On 64-bit systems, this will just be out of bounds
    let code = "(1, 2, 3).99999999";
    let result = parse_and_eval(code);
    assert!(result.is_err());
    // Should get either overflow or out of bounds error
}

// ============================================================================
// ITERATIVE TEARDOWN TESTS
// ============================================================================

/// Runs `work` on a fresh thread with a 1 MiB stack, far too small for a
/// recursive drop of a million-deep value.
fn run_on_small_stack(work: fn()) {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(work)
        .expect("the small-stack thread spawns")
        .join()
        .expect("the small-stack thread finishes");
}

#[test]
fn dropping_a_long_core_constructor_chain_is_iterative() {
    run_on_small_stack(|| {
        let mut list = parlang_core::Value::con("Nil", Vec::new());
        for _ in 0..1_000_000 {
            list = parlang_core::Value::con("Cons", vec![parlang_core::Value::Int(1), list]);
        }
        drop(list);
    });
}

#[test]
fn dropping_a_long_core_environment_chain_is_iterative() {
    run_on_small_stack(|| {
        let mut env = parlang_core::Environment::new();
        for index in 0..1_000_000_i64 {
            env = env.extend("x", parlang_core::Value::Int(index));
        }
        drop(env);
    });
}

#[test]
fn dropping_a_core_value_keeps_a_shared_tail_intact() {
    let nil = parlang_core::Value::con("Nil", Vec::new());
    let tail = parlang_core::Value::con("Cons", vec![parlang_core::Value::Int(2), nil.clone()]);
    let list = parlang_core::Value::con("Cons", vec![parlang_core::Value::Int(1), tail.clone()]);
    drop(list);
    assert_eq!(
        tail,
        parlang_core::Value::con("Cons", vec![parlang_core::Value::Int(2), nil])
    );
}

// ============================================================================
// PREFIX NEGATION TESTS
// ============================================================================

/// Runs `src` on the surface evaluator and on Core, returning both outputs.
fn run_both(src: &str) -> (Result<String, String>, Result<String, String>) {
    let source = src.to_string();
    run_on_evaluator_stack(move || {
        let program = parlang::parse_program(&source)?;
        let (runnable, shown) = parlang::pipeline::prepare_surface(&program)?;
        let surface = match parlang::eval::eval_program(&runnable, &Environment::new()) {
            Ok(value) => parlang::output::surface_output(&value, &shown).map_err(|e| e.clone()),
            Err(error) => Err(error.to_string()),
        };
        let core = parlang::pipeline::run_core(&program).map_err(|e| e.clone());
        Ok::<_, String>((surface, core))
    })
    .expect("the evaluator worker runs")
    .expect("the program parses and typechecks")
}

/// Asserts that both evaluators print `expected` for `src`.
fn assert_both(src: &str, expected: &str) {
    let (surface, core) = run_both(src);
    assert_eq!(surface.expect("surface runs").trim_end(), expected, "{src}");
    assert_eq!(core.expect("core runs").trim_end(), expected, "{src}");
}

/// Asserts that both evaluators print the same text for `src`.
fn assert_same(src: &str) {
    let (surface, core) = run_both(src);
    let surface_text = surface.expect("surface runs");
    let core_text = core.expect("core runs");
    assert_eq!(surface_text.trim_end(), core_text.trim_end(), "{src}");
}

#[test]
fn prefix_negation_respects_precedence_on_both_evaluators() {
    assert_both("- 1 - 2", "-3");
    assert_both("- 2 * 3 + 1", "-5");
    assert_both("10 + - 2 * 3", "4");
}

#[test]
fn prefix_negation_of_variables_and_floats_on_both_evaluators() {
    assert_both("let x = 4 in - x", "-4");
    assert_both("(fun x -> - x) 7", "-7");
    assert_both("let y = 1.5 in - y", "-1.5");
    assert_both("(- 3)", "-3");
}

#[test]
fn prefix_negation_flips_the_sign_of_zero_on_both_evaluators() {
    assert_both("- 0.0 == 0.0", "false");
    assert_both("- (- 0.0) == 0.0", "true");
    assert_same("- 0.0");
    assert_same("- (- 0.0)");
}

#[test]
fn prefix_negation_of_i64_min_overflows_on_both_evaluators() {
    let (surface, core) = run_both("let m = -9223372036854775807 - 1 in - m");
    let surface_error = surface.expect_err("surface reports overflow");
    assert!(surface_error.contains("overflow"), "{surface_error}");
    assert!(core.is_err());
}

#[test]
fn prefix_negation_rejects_a_non_numeric_operand() {
    let program = parlang::parse_program("- true").expect("parses");
    assert!(parlang::pipeline::prepare_surface(&program).is_err());
}
