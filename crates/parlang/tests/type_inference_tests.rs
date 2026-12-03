/// Integration tests for type inference system
/// These tests verify the complete type inference pipeline
use parlang::{parse_expr as parse, parse_program, typecheck, typecheck_program, Type, TypeError};

#[test]
fn test_complete_program_int() {
    let expr = parse("let x = 42 in x").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_complete_program_bool() {
    let expr = parse("let b = true in b").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Bool);
}

#[test]
fn test_complete_program_function_application() {
    let expr = parse("let f = fun x -> x in f 10").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_complete_program_if_then_else() {
    let expr = parse("if true then 1 else 2").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_complete_program_arithmetic() {
    let programs = vec![
        "1 + 2",
        "10 - 5",
        "3 * 4",
        "20 / 4",
        "let x = 10 in let y = 20 in x + y",
    ];

    for source in programs {
        let expr = parse(source).unwrap();
        let ty = typecheck(&expr).unwrap();
        assert_eq!(ty, Type::Int, "Failed for program: {source}");
    }
}

#[test]
fn test_complete_program_comparison() {
    let programs = vec!["5 > 3", "5 >= 3", "3 < 5", "3 <= 5", "1 == 1", "1 != 2"];

    for source in programs {
        let expr = parse(source).unwrap();
        let ty = typecheck(&expr).unwrap();
        assert_eq!(ty, Type::Bool, "Failed for program: {source}");
    }
}

#[test]
fn test_complete_program_higher_order_function() {
    let expr = parse("let apply = fun f -> fun x -> f x in apply").unwrap();
    let ty = typecheck(&expr).unwrap();
    // apply should have type: (a -> b) -> a -> b (with some type variables)
    assert!(matches!(ty, Type::Fun(_, _)));
}

#[test]
fn test_complete_program_curried_function() {
    let expr = parse("let add = fun x -> fun y -> x + y in add 5 10").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_complete_program_let_polymorphism() {
    // id should be usable at multiple types
    let expr = parse("let id = fun x -> x in let a = id 42 in let b = id true in b").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Bool);
}

#[test]
fn test_complete_program_nested_let() {
    let expr = parse("let x = 1 in let y = 2 in let z = 3 in x + y + z").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_complete_program_function_composition() {
    let expr = parse("let f = fun x -> x + 1 in let g = fun y -> y * 2 in f (g 5)").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_error_type_mismatch_add() {
    let expr = parse("1 + true").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_err());
}

#[test]
fn test_error_type_mismatch_if_condition() {
    let expr = parse("if 1 then 2 else 3").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_err());
}

#[test]
fn test_error_type_mismatch_if_branches() {
    let expr = parse("if true then 1 else false").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_err());
}

#[test]
fn test_error_unbound_variable() {
    let expr = parse("x + 1").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_err());
}

#[test]
fn test_error_unbound_variable_in_function() {
    let expr = parse("fun x -> y + x").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_err());
}

#[test]
fn test_complex_polymorphic_program() {
    // const function: a -> b -> a
    let expr = parse(
        "let const = fun x -> fun y -> x in let a = const 42 100 in let b = const 10 20 in a + b",
    )
    .unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_type_preserving_evaluation() {
    // Programs that type check should also evaluate successfully
    let programs = vec![
        ("42", Type::Int),
        ("true", Type::Bool),
        ("1 + 2", Type::Int),
        ("if true then 1 else 2", Type::Int),
        ("let x = 10 in x", Type::Int),
        ("(fun x -> x) 42", Type::Int),
        ("let id = fun x -> x in id true", Type::Bool),
    ];

    for (source, expected_type) in programs {
        use parlang::{eval, Environment};

        let expr = parse(source).unwrap();
        let ty = typecheck(&expr).unwrap();
        assert_eq!(ty, expected_type, "Failed for program: {source}");

        // Also verify it evaluates without runtime errors
        let result = eval(&expr, &Environment::new());
        assert!(result.is_ok(), "Evaluation failed for program: {source}");
    }
}

#[test]
fn test_function_type_structure() {
    let expr = parse("fun x -> x + 1").unwrap();
    let ty = typecheck(&expr).unwrap();

    if let Type::Fun(arg, ret) = ty {
        assert_eq!(*arg, Type::Int);
        assert_eq!(*ret, Type::Int);
    } else {
        panic!("Expected function type");
    }
}

#[test]
fn test_curried_function_type_structure() {
    let expr = parse("fun x -> fun y -> x + y").unwrap();
    let ty = typecheck(&expr).unwrap();

    // Should be: Int -> (Int -> Int)
    if let Type::Fun(arg1, rest) = ty {
        assert_eq!(*arg1, Type::Int);
        if let Type::Fun(arg2, ret) = *rest {
            assert_eq!(*arg2, Type::Int);
            assert_eq!(*ret, Type::Int);
        } else {
            panic!("Expected function type for second argument");
        }
    } else {
        panic!("Expected function type");
    }
}

#[test]
fn test_identity_function_polymorphic() {
    // Identity function should work with any type
    let programs = vec![
        ("let id = fun x -> x in id 42", Type::Int),
        ("let id = fun x -> x in id true", Type::Bool),
    ];

    for (source, expected_type) in programs {
        let expr = parse(source).unwrap();
        let ty = typecheck(&expr).unwrap();
        assert_eq!(ty, expected_type, "Failed for program: {source}");
    }
}

#[test]
fn test_shadowing() {
    let expr = parse("let x = 1 in let x = true in x").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Bool);
}

#[test]
fn test_nested_functions() {
    let expr =
        parse("let outer = fun x -> let inner = fun y -> x + y in inner in outer 5 10").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_type_env_default() {
    use parlang::TypeEnv;
    let mut env1 = TypeEnv::new();
    let mut env2 = TypeEnv::default();
    // Both should have the same initial counter value and the same built-in
    // tables; those are `HashMap`s whose `Debug` order differs between
    // instances, so compare them by lookup.
    assert_eq!(env1.fresh_var(), env2.fresh_var());
    for class in ["Eq", "Ord"] {
        assert_eq!(env1.class_info(class), env2.class_info(class), "{class}");
    }
    for method in ["eq", "compare"] {
        assert_eq!(
            env1.method_info(method),
            env2.method_info(method),
            "{method}"
        );
    }
    for ctor in ["LT", "EQ", "GT"] {
        let owner1 = env1
            .lookup_constructor(ctor)
            .map(|info| info.sum_type_name.clone());
        let owner2 = env2
            .lookup_constructor(ctor)
            .map(|info| info.sum_type_name.clone());
        assert_eq!(owner1, owner2, "{ctor}");
        assert_eq!(owner1.as_deref(), Some("Ordering"), "{ctor}");
    }
}

#[test]
fn test_type_error_display_unbound_variable() {
    use parlang::TypeError;
    let error = TypeError::UnboundVariable("x".to_string());
    assert_eq!(format!("{error}"), "Unbound variable: x");
}

#[test]
fn test_type_error_display_unification_error() {
    use parlang::TypeError;
    let error = TypeError::UnificationError(Box::new(Type::Int), Box::new(Type::Bool));
    assert_eq!(format!("{error}"), "Cannot unify types: Int and Bool");
}

#[test]
fn test_type_error_display_occurs_check() {
    use parlang::{TypeError, TypeVar};
    let error = TypeError::OccursCheckFailed(TypeVar(0), Type::Int);
    assert_eq!(format!("{error}"), "Occurs check failed: t0 occurs in Int");
}

#[test]
fn test_type_error_display_recursion() {
    use parlang::TypeError;
    let error = TypeError::RecursionRequiresAnnotation;
    assert_eq!(
        format!("{error}"),
        "Recursive functions require type annotations"
    );
}

#[test]
fn test_recursion_supported() {
    // Recursive functions are now fully supported in the typechecker
    let expr = parse("rec f -> fun x -> f x").unwrap();
    let result = typecheck(&expr);
    assert!(
        result.is_ok(),
        "Recursive functions should be supported: {result:?}"
    );
    // The type should be a function type
    if let Ok(ty) = result {
        assert!(matches!(ty, parlang::Type::Fun(_, _)));
    }
}

#[test]
fn test_tuple_type_inference() {
    assert_eq!(
        typecheck(&parse("(1, 2)").unwrap()).unwrap(),
        Type::Tuple(vec![Type::Int, Type::Int])
    );
    assert_eq!(
        typecheck(&parse("((1, true), 'c')").unwrap()).unwrap(),
        Type::Tuple(vec![Type::Tuple(vec![Type::Int, Type::Bool]), Type::Char,])
    );
    assert_eq!(
        typecheck(&parse("let id = fun x -> x in (id 1, id true)").unwrap()).unwrap(),
        Type::Tuple(vec![Type::Int, Type::Bool])
    );
    assert_eq!(
        typecheck(&parse("(fun p -> p) (1, 2)").unwrap()).unwrap(),
        Type::Tuple(vec![Type::Int, Type::Int])
    );
}

#[test]
fn test_tuple_proj_type_inference() {
    assert_eq!(typecheck(&parse("(1, 2).0").unwrap()).unwrap(), Type::Int);
    assert_eq!(
        typecheck(&parse("(1, true).1").unwrap()).unwrap(),
        Type::Bool
    );
    assert_eq!(
        typecheck(&parse("let t = ((1, 2), 3) in t.0.1").unwrap()).unwrap(),
        Type::Int
    );
    assert_eq!(
        typecheck(&parse("(1, 2).5").unwrap()),
        Err(TypeError::TupleIndexOutOfBounds(5, 2))
    );
    assert!(matches!(
        typecheck(&parse("fun p -> p.0").unwrap()),
        Err(TypeError::TupleExpected(_))
    ));
    assert!(matches!(
        typecheck(&parse("let x = 42 in x.0").unwrap()),
        Err(TypeError::TupleExpected(_))
    ));
}

#[test]
fn test_match_type_inference() {
    // Simple literal match returning Bool.
    assert_eq!(
        typecheck(&parse("match 1 with | 1 -> true | _ -> false").unwrap()).unwrap(),
        Type::Bool
    );

    // Arm result types must agree.
    assert!(matches!(
        typecheck(&parse("match 1 with | 0 -> 1 | _ -> true").unwrap()),
        Err(TypeError::UnificationError(_, _))
    ));

    // Pattern must agree with the scrutinee type.
    assert!(typecheck(&parse("match 1 with | true -> 1 | _ -> 2").unwrap()).is_err());
}

#[test]
fn test_match_tuple_patterns() {
    // Tuple pattern binds its components.
    assert_eq!(
        typecheck(&parse("match (1, true) with | (n, b) -> if b then n else 0").unwrap()).unwrap(),
        Type::Int
    );

    // A function over a tuple pattern swaps the components.
    let swap_ty = typecheck(&parse("fun p -> match p with | (a, b) -> (b, a)").unwrap()).unwrap();
    let Type::Fun(arg, ret) = swap_ty else {
        panic!("expected a function type");
    };
    let (Type::Tuple(arg_elems), Type::Tuple(ret_elems)) = (*arg, *ret) else {
        panic!("expected tuple -> tuple");
    };
    assert_eq!(arg_elems.len(), 2);
    assert_eq!(ret_elems.len(), 2);
    assert_eq!(arg_elems[0], ret_elems[1]);
    assert_eq!(arg_elems[1], ret_elems[0]);
}

#[test]
fn test_match_constructor_patterns() {
    // Registered constructor pattern.
    let option_src =
        "data Option a = Some a | None ;\nmatch Some 42 with | Some n -> n + 1 | None -> 0";
    assert_eq!(
        typecheck_program(&parse_program(option_src).unwrap()).unwrap(),
        Type::Int
    );

    // Constructor arity mismatch in a pattern.
    let arity_src = "data Option a = Some a | None ;\nmatch Some 42 with | Some -> 0 | None -> 1";
    assert!(matches!(
        typecheck_program(&parse_program(arity_src).unwrap()),
        Err(TypeError::ConstructorArityMismatch(_, _, _))
    ));

    // Constructor of the wrong sum type.
    let wrong_src = "data Color = Red | Green ;\ndata Option a = Some a | None ;\nmatch Some 42 with | Red -> 0 | Some n -> n";
    assert!(typecheck_program(&parse_program(wrong_src).unwrap()).is_err());
}

#[test]
fn test_match_record_patterns() {
    // Record subset pattern.
    assert_eq!(
        typecheck(&parse("let r = {name: 42, age: 30} in match r with | {name: n} -> n").unwrap())
            .unwrap(),
        Type::Int
    );

    // Record pattern with an unknown field.
    assert!(matches!(
        typecheck(&parse("let r = {name: 42, age: 30} in match r with | {nope: n} -> n").unwrap()),
        Err(TypeError::FieldNotFound(_, _))
    ));

    // Record pattern against an unresolved scrutinee.
    assert!(matches!(
        typecheck(&parse("fun r -> match r with | {name: n} -> n").unwrap()),
        Err(TypeError::RecordExpected(_))
    ));
}

#[test]
fn test_match_unknown_constructors_are_rejected() {
    // A constructor pattern without a `data` declaration is a type error.
    assert_eq!(
        typecheck(&parse("match 1 with | Foo x -> x | _ -> 0").unwrap()),
        Err(TypeError::UnknownConstructor("Foo".to_string()))
    );

    // String literals desugar to `Cons`/`Nil`, which need a `List` declaration.
    assert_eq!(
        typecheck(&parse("match \"ab\" with | Cons c rest -> c | Nil -> 'z'").unwrap()),
        Err(TypeError::UnknownConstructor("Cons".to_string()))
    );

    let declared = concat!(
        "data List a = Nil | Cons a (List a) ; ",
        "match \"ab\" with | Cons c rest -> c | Nil -> 'z'"
    );
    assert_eq!(
        typecheck_program(&parse_program(declared).unwrap()).unwrap(),
        Type::Char
    );
}

#[test]
fn test_toplevel_declaration_type_inference() {
    // Top-level declarations are inferred left-to-right before the body.
    let program = parse_program("let x = 1; 2").unwrap();
    let result = typecheck_program(&program);
    assert!(result.is_ok());
}

#[test]
fn test_toplevel_illtyped_rejected() {
    let program = parse_program("let x = 1; let y = x + true; 0").unwrap();
    let result = typecheck_program(&program);

    assert!(matches!(
        result,
        Err(parlang::TypeError::UnificationError(_, _))
    ));
}

#[test]
fn test_toplevel_welltyped_accepted() {
    let program = parse_program("let x = 1; let y = x + 2; y").unwrap();
    let ty = typecheck_program(&program).unwrap();

    assert_eq!(ty, Type::Int);
}

#[test]
fn test_toplevel_generalization() {
    let program =
        parse_program("let id = fun x -> x; let number = id 1; let flag = id true; flag").unwrap();
    let ty = typecheck_program(&program).unwrap();

    assert_eq!(ty, Type::Bool);
}

// ===== Recursive Function Type Inference Tests =====

#[test]
fn test_rec_factorial_type() {
    // Test factorial: rec f -> fun n -> if n == 0 then 1 else n * f (n - 1)
    let expr = parse("rec f -> fun n -> if n == 0 then 1 else n * f (n - 1)").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Fun(Box::new(Type::Int), Box::new(Type::Int)));
}

#[test]
fn test_rec_fibonacci_type() {
    // Test fibonacci: rec fib -> fun n -> if n == 0 then 0 else if n == 1 then 1 else fib (n - 1) + fib (n - 2)
    let expr = parse(
        "rec fib -> fun n -> if n == 0 then 0 else if n == 1 then 1 else fib (n - 1) + fib (n - 2)",
    )
    .unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Fun(Box::new(Type::Int), Box::new(Type::Int)));
}

#[test]
fn test_rec_identity_type() {
    // Test recursive identity (though not truly recursive): rec f -> fun x -> x
    let expr = parse("rec f -> fun x -> x").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_ok());
    // Should be a function type t -> t (polymorphic)
    if let Ok(ty) = result {
        assert!(matches!(ty, Type::Fun(_, _)));
    }
}

#[test]
fn test_rec_with_let_binding() {
    // Test recursive function used in let binding
    let expr = parse("let fact = rec f -> fun n -> if n == 0 then 1 else n * f (n - 1) in fact 5")
        .unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_rec_curried_function() {
    let expr = parse("rec f -> fun x -> fun y -> if y == 0 then x else f (x + 1) (y - 1)").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(
        ty,
        Type::Fun(
            Box::new(Type::Int),
            Box::new(Type::Fun(Box::new(Type::Int), Box::new(Type::Int)))
        )
    );
}

#[test]
fn test_rec_curried_sum_helper_type() {
    let expr = parse(
        "rec sum_helper -> fun acc -> fun n -> if n == 0 then acc else sum_helper (acc + n) (n - 1)",
    )
    .unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(
        ty,
        Type::Fun(
            Box::new(Type::Int),
            Box::new(Type::Fun(Box::new(Type::Int), Box::new(Type::Int)))
        )
    );
}

#[test]
fn test_rec_occurs_check_still_fires() {
    let expr = parse("rec f -> f f").unwrap();
    assert!(matches!(
        typecheck(&expr),
        Err(parlang::TypeError::OccursCheckFailed(_, _))
    ));
}

#[test]
fn test_rec_boolean_return() {
    // Test recursive function returning boolean: rec f -> fun n -> if n == 0 then true else false
    let expr = parse("rec f -> fun n -> if n == 0 then true else false").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Fun(Box::new(Type::Int), Box::new(Type::Bool)));
}

#[test]
fn test_rec_with_comparison() {
    // Test recursive function with comparison: rec f -> fun n -> if n <= 1 then n else f (n - 1) + f (n - 2)
    let expr = parse("rec f -> fun n -> if n <= 1 then n else f (n - 1) + f (n - 2)").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Fun(Box::new(Type::Int), Box::new(Type::Int)));
}

#[test]
fn test_rec_type_error_inconsistent() {
    // Test type error: recursive function with inconsistent return types
    // rec f -> fun n -> if n == 0 then 1 else true (returns Int vs Bool)
    let expr = parse("rec f -> fun n -> if n == 0 then 1 else true").unwrap();
    let result = typecheck(&expr);
    // This should fail because if branches have different types
    assert!(
        result.is_err(),
        "Should fail: inconsistent return types in if branches"
    );
    if let Err(e) = result {
        assert!(matches!(e, parlang::TypeError::UnificationError(_, _)));
    }
}

#[test]
fn test_rec_type_error_wrong_argument() {
    // Test type error: recursive function called with wrong argument type
    // rec f -> fun n -> if n == 0 then 1 else f true  (f expects Int but gets Bool)
    let expr = parse("rec f -> fun n -> if n == 0 then 1 else f true").unwrap();
    let result = typecheck(&expr);
    assert!(
        result.is_err(),
        "Should fail: recursive function called with wrong type"
    );
    if let Err(e) = result {
        assert!(matches!(e, parlang::TypeError::UnificationError(_, _)));
    }
}

#[test]
fn test_rec_polymorphic() {
    // Test that recursive identity function maintains its type
    // Note: rec f -> fun x -> x is not polymorphic in the same way as let-bound functions
    // because the recursive binding is monomorphic
    let expr = parse("rec f -> fun x -> x").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_ok());

    // Test a simpler case: use the recursive function at one type
    let expr2 = parse("let id = rec f -> fun x -> x in id 42").unwrap();
    let ty = typecheck(&expr2).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_rec_nested_recursion() {
    // Test nested recursive function: rec outer -> fun x -> rec inner -> fun y -> inner y
    let expr = parse("rec outer -> fun x -> rec inner -> fun y -> y").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_ok());
}

// ============================================
// Character Type Inference Tests
// ============================================

#[test]
fn test_infer_char_literal() {
    let expr = parse("'a'").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Char);

    let expr2 = parse("'\\n'").unwrap();
    let ty2 = typecheck(&expr2).unwrap();
    assert_eq!(ty2, Type::Char);
}

#[test]
fn test_char_comparison_types() {
    // Equality comparisons
    let expr1 = parse("'a' == 'b'").unwrap();
    let ty1 = typecheck(&expr1).unwrap();
    assert_eq!(ty1, Type::Bool);

    let expr2 = parse("'a' != 'z'").unwrap();
    let ty2 = typecheck(&expr2).unwrap();
    assert_eq!(ty2, Type::Bool);

    // Ordering comparisons
    let expr3 = parse("'a' < 'z'").unwrap();
    let ty3 = typecheck(&expr3).unwrap();
    assert_eq!(ty3, Type::Bool);

    let expr4 = parse("'x' <= 'y'").unwrap();
    let ty4 = typecheck(&expr4).unwrap();
    assert_eq!(ty4, Type::Bool);
}

#[test]
fn test_char_in_function() {
    // Function taking char and returning bool
    let expr = parse("fun c -> c == 'a'").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_ok());

    // Function taking char and returning char
    let expr2 = parse("fun c -> c").unwrap();
    let result2 = typecheck(&expr2);
    assert!(result2.is_ok());
}

#[test]
fn test_char_type_error_arithmetic() {
    // Cannot add chars
    let expr = parse("'a' + 'b'").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_err());

    // Cannot subtract chars
    let expr2 = parse("'a' - 'b'").unwrap();
    let result2 = typecheck(&expr2);
    assert!(result2.is_err());

    // Cannot multiply chars
    let expr3 = parse("'a' * 'b'").unwrap();
    let result3 = typecheck(&expr3);
    assert!(result3.is_err());

    // Cannot divide chars
    let expr4 = parse("'a' / 'b'").unwrap();
    let result4 = typecheck(&expr4);
    assert!(result4.is_err());
}

#[test]
fn test_char_type_error_mixed() {
    // Cannot compare char with int
    let expr = parse("'a' == 42").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_err());

    // Cannot order compare char with int
    let expr2 = parse("'a' < 42").unwrap();
    let result2 = typecheck(&expr2);
    assert!(result2.is_err());
}

#[test]
fn test_char_in_let() {
    let expr = parse("let c = 'x' in c").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Char);
}

#[test]
fn test_char_in_if() {
    let expr = parse("if 'a' == 'a' then 'b' else 'c'").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Char);
}

#[test]
fn test_char_polymorphic_function() {
    // Identity function can work with char
    let expr = parse("let id = fun x -> x in id 'a'").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Char);
}

#[test]
fn test_unit_type_empty_tuple() {
    // Empty tuple should have unit type
    let expr = parse("()").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Unit);
}

#[test]
fn test_unit_type_in_let() {
    // Let binding with unit value
    let expr = parse("let u = () in u").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Unit);
}

#[test]
fn test_unit_function_arg() {
    // Function that takes unit and returns int
    let expr = parse("let f = fun u -> 42 in f ()").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_unit_function_return() {
    // Function that returns unit
    let expr = parse("fun x -> ()").unwrap();
    let ty = typecheck(&expr).unwrap();
    // Should be t0 -> ()
    match ty {
        Type::Fun(_, ret) => {
            assert_eq!(*ret, Type::Unit);
        }
        _ => panic!("Expected function type, got: {ty:?}"),
    }
}

#[test]
fn test_unit_in_if() {
    // If expression with unit branches
    let expr = parse("if true then () else ()").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Unit);
}

#[test]
fn test_rec_bare_var_type_checks() {
    // `rec x -> x` type-checks successfully (bind_var short-circuits before
    // the occurs check when both sides are the same variable).
    let expr = parse("rec x -> x").unwrap();
    let result = typecheck(&expr);
    assert!(result.is_ok());
}

#[test]
fn test_rec_int_body_infers_int() {
    // A non-function recursive body is allowed; `rec x -> 42` infers Int.
    let expr = parse("rec x -> 42").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Int);
}

#[test]
fn test_rec_self_application_occurs_check() {
    // `rec f -> f f` fails the occurs check.
    let expr = parse("rec f -> f f").unwrap();
    assert!(matches!(
        typecheck(&expr),
        Err(parlang::TypeError::OccursCheckFailed(_, _))
    ));
}

#[test]
fn test_rec_factorial_infers_int_to_int() {
    // The factorial form infers Int -> Int.
    let expr = parse("rec f -> fun n -> if n == 0 then 1 else n * f (n - 1)").unwrap();
    let ty = typecheck(&expr).unwrap();
    assert_eq!(ty, Type::Fun(Box::new(Type::Int), Box::new(Type::Int)));
}
