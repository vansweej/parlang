/// Tests for sum type (algebraic data type) functionality
use parlang::{eval, parse_expr as parse, Environment};

/// Test parsing a simple Option type definition
#[test]
fn test_parse_option_type() {
    let input = "data Option a = Some a | None in 42";
    let result = parse(input);
    assert!(result.is_ok(), "Failed to parse: {:?}", result.err());
}

/// Test parsing an Either type definition
#[test]
fn test_parse_either_type() {
    let input = "data Either a b = Left a | Right b in 0";
    let result = parse(input);
    assert!(result.is_ok(), "Failed to parse: {:?}", result.err());
}

/// Test parsing a List type definition
#[test]
fn test_parse_list_type() {
    let input = "data List a = Nil | Cons a (List a) in 0";
    let result = parse(input);
    assert!(result.is_ok(), "Failed to parse: {:?}", result.err());
}

/// Test parsing a constructor with no arguments
#[test]
fn test_parse_constructor_no_args() {
    let input = "None";
    let result = parse(input);
    assert!(result.is_ok(), "Failed to parse: {:?}", result.err());
}

/// Test parsing a constructor with one argument
#[test]
fn test_parse_constructor_one_arg() {
    let input = "Some 42";
    let result = parse(input);
    assert!(result.is_ok(), "Failed to parse: {:?}", result.err());
}

/// Test parsing a constructor with multiple arguments
#[test]
fn test_parse_constructor_multiple_args() {
    let input = "Cons 1 rest";
    let result = parse(input);
    assert!(result.is_ok(), "Failed to parse: {:?}", result.err());
}

/// Test parsing constructor pattern in match
#[test]
fn test_parse_constructor_pattern() {
    let input = r"
        data Option a = Some a | None in
        match None with
        | Some x -> x
        | None -> 0
    ";
    let result = parse(input);
    assert!(result.is_ok(), "Failed to parse: {:?}", result.err());
}

/// Test Option type with Some constructor
#[test]
fn test_option_some() {
    let input = r"
        data Option a = Some a | None in
        let x = Some 42 in
        match x with
        | Some n -> n
        | None -> 0
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "42");
}

/// Test Option type with None constructor
#[test]
fn test_option_none() {
    let input = r"
        data Option a = Some a | None in
        let x = None in
        match x with
        | Some n -> n
        | None -> 0
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "0");
}

/// Test Either type with Left constructor
#[test]
fn test_either_left() {
    let input = r"
        data Either a b = Left a | Right b in
        let x = Left 10
        in match x with
        | Left n -> n
        | Right m -> m
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "10");
}

/// Test Either type with Right constructor
#[test]
fn test_either_right() {
    let input = r"
        data Either a b = Left a | Right b in
        let x = Right 20
        in match x with
        | Left n -> n
        | Right m -> m
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "20");
}

/// Test List type with Nil
#[test]
fn test_list_nil() {
    let input = r"
        data List a = Nil | Cons a (List a) in
        let list = Nil
        in match list with
        | Nil -> 0
        | Cons head tail -> head
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "0");
}

/// Test List type with Cons
#[test]
fn test_list_cons() {
    let input = r"
        data List a = Nil | Cons a (List a) in
        let list = Cons 1 (Cons 2 (Cons 3 Nil))
        in match list with
        | Nil -> 0
        | Cons head tail -> head
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "1");
}

/// Test nested pattern matching
#[test]
fn test_nested_pattern_matching() {
    let input = r"
        data Option a = Some a | None in
        let x = Some (Some 42)
        in match x with
        | Some (Some n) -> n
        | Some None -> 0
        | None -> 0
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "42");
}

/// Test recursive list sum function
#[test]
fn test_recursive_list_sum() {
    let input = r"
        data List a = Nil | Cons a (List a) in
        let sum = rec sum -> fun list ->
            match list with
            | Nil -> 0
            | Cons head tail -> head + sum tail
        in let list = Cons 1 (Cons 2 (Cons 3 Nil))
        in sum list
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "6");
}

/// Test recursive list length function
#[test]
fn test_recursive_list_length() {
    let input = r"
        data List a = Nil | Cons a (List a) in
        let length = rec length -> fun list ->
            match list with
            | Nil -> 0
            | Cons head tail -> 1 + length tail
        in let list = Cons 1 (Cons 2 (Cons 3 (Cons 4 Nil)))
        in length list
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "4");
}

/// Test wildcard pattern with constructor
#[test]
fn test_constructor_wildcard_pattern() {
    let input = r"
        data Option a = Some a | None in
        let x = Some 99
        in match x with
        | Some _ -> 1
        | None -> 0
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "1");
}

/// Test constructor arity error
#[test]
fn test_constructor_arity_error() {
    let input = r"
        data Option a = Some a | None in
        Some 1 2
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_err(), "Should fail with arity error");
}

/// Test unknown constructor error
#[test]
fn test_unknown_constructor_error() {
    let input = "UnknownConstructor 42";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_err(), "Should fail with unknown constructor");
}

/// Test pattern match on wrong constructor
#[test]
fn test_pattern_match_wrong_constructor() {
    let input = r"
        data Option a = Some a | None in
        let x = None
        in match x with
        | Some n -> n
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_err(), "Should fail - pattern doesn't match");
}

/// Test Display for Variant values
#[test]
fn test_variant_display() {
    let input = r"
        data Option a = Some a | None in
        Some 42
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "Some(42)");
}

/// Test Display for Variant with no arguments
#[test]
fn test_variant_display_no_args() {
    let input = r"
        data Option a = Some a | None in
        None
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "None");
}

/// Test Display for nested Variant
#[test]
fn test_variant_display_nested() {
    let input = r"
        data List a = Nil | Cons a (List a) in
        Cons 1 (Cons 2 Nil)
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "Cons(1, Cons(2, Nil))");
}

/// Test multiple type definitions in scope
#[test]
fn test_multiple_type_definitions() {
    let input = r"
        data Option a = Some a | None in
        data Either a b = Left a | Right b in
        let x = Some 10
        in let y = Left 20
        in match x with
        | Some n -> n
        | None -> match y with
            | Left m -> m
            | Right m -> m
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "10");
}

/// Test constructor equality in pattern matching
#[test]
fn test_constructor_equality() {
    let input = r"
        data Bool2 = True2 | False2 in
        let x = True2
        in match x with
        | True2 -> 1
        | False2 -> 0
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "1");
}

/// Test Tree type (binary tree)
#[test]
fn test_tree_type() {
    let input = r"
        data Tree a = Leaf | Node a (Tree a) (Tree a) in
        let tree = Node 5 (Node 3 Leaf Leaf) (Node 7 Leaf Leaf)
        in match tree with
        | Leaf -> 0
        | Node value left right -> value
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "5");
}

/// Test Result type pattern
#[test]
fn test_result_type() {
    let input = r"
        data Result a b = Ok a | Err b in
        let r = Ok 100
        in match r with
        | Ok value -> value
        | Err _ -> 0
    ";
    let expr = parse(input).expect("Parse failed");
    let result = eval(&expr, &Environment::new());
    assert!(result.is_ok(), "Eval failed: {:?}", result.err());
    assert_eq!(format!("{}", result.unwrap()), "100");
}

/// `P Int Int` declares two atomic fields, not one applied type
#[test]
fn test_payload_two_int_fields() {
    let input = "data P = P Int Int in match P 1 2 with | P a b -> a + b";
    let expr = parse(input).expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), Ok(parlang::Type::Int));
    let result = eval(&expr, &Environment::new());
    assert_eq!(format!("{}", result.expect("Eval failed")), "3");
}

/// `SCons Char Str` declares two fields
#[test]
fn test_payload_char_and_recursive_field() {
    let input =
        "data Str = SNil | SCons Char Str in match SNil with | SNil -> 0 | SCons c rest -> 1";
    let expr = parse(input).expect("Parse failed");
    let parlang::Expr::TypeDef { constructors, .. } = &expr else {
        panic!("expected TypeDef, got {expr:?}");
    };
    assert_eq!(constructors[1].1.len(), 2);
    assert_eq!(parlang::typecheck(&expr), Ok(parlang::Type::Int));
}

/// Parenthesised applications still work as payload fields
#[test]
fn test_payload_parenthesised_application() {
    let input = "data List a = Nil | Cons a (List a) in Cons 1 (Cons 2 Nil)";
    let expr = parse(input).expect("Parse failed");
    assert_eq!(
        parlang::typecheck(&expr),
        Ok(parlang::Type::SumType(
            "List".to_string(),
            vec![parlang::Type::Int]
        ))
    );
}

/// Applying a base type in a payload is a type error at declaration time
#[test]
fn test_payload_applied_base_type_is_arity_error() {
    let expr = parse("data Bad = Bad (Int Int) in 0").expect("Parse failed");
    assert_eq!(
        parlang::typecheck(&expr),
        Err(parlang::TypeError::TypeConstructorArityMismatch(
            "Int".to_string(),
            0,
            1
        ))
    );
    let program = parlang::parse_program("data Bad = Bad (Bool Int) ;\n0").expect("Parse failed");
    assert_eq!(
        parlang::typecheck_program(&program),
        Err(parlang::TypeError::TypeConstructorArityMismatch(
            "Bool".to_string(),
            0,
            1
        ))
    );
}

/// Applying a data type to the wrong number of arguments is a type error
#[test]
fn test_payload_wrong_data_arity_is_error() {
    let expr = parse("data T a = T (T a a) in 0").expect("Parse failed");
    assert_eq!(
        parlang::typecheck(&expr),
        Err(parlang::TypeError::TypeConstructorArityMismatch(
            "T".to_string(),
            1,
            2
        ))
    );
    let expr = parse("data L a = N | C a (L) in 0").expect("Parse failed");
    assert_eq!(
        parlang::typecheck(&expr),
        Err(parlang::TypeError::TypeConstructorArityMismatch(
            "L".to_string(),
            1,
            0
        ))
    );
}

/// Expected error for an unknown type constructor name in a data payload
fn unknown_payload_type(name: &str) -> Result<parlang::Type, parlang::TypeError> {
    Err(parlang::TypeError::UnboundVariable(format!(
        "Unknown type constructor in data declaration: {name}"
    )))
}

/// An unknown bare payload name is rejected at declaration time
#[test]
fn test_payload_unknown_name_is_error() {
    let expr = parse("data T = C Foo in 0").expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), unknown_payload_type("Foo"));
    let program = parlang::parse_program("data T = C Foo ;\n0").expect("Parse failed");
    assert_eq!(
        parlang::typecheck_program(&program),
        unknown_payload_type("Foo")
    );
}

/// An unknown applied payload head is rejected at declaration time
#[test]
fn test_payload_unknown_applied_head_is_error() {
    let expr = parse("data T = C (Foo Int) in 0").expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), unknown_payload_type("Foo"));
    let program = parlang::parse_program("data T = C (Foo Int) ;\n0").expect("Parse failed");
    assert_eq!(
        parlang::typecheck_program(&program),
        unknown_payload_type("Foo")
    );
}

/// Unknown names nested in applications and function fields are rejected
#[test]
fn test_payload_unknown_nested_name_is_error() {
    let source = "data List a = Nil | Cons a (List a) in data T = C (List Foo) in 0";
    let expr = parse(source).expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), unknown_payload_type("Foo"));
    let expr = parse("data T = C (Int -> Foo) in 0").expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), unknown_payload_type("Foo"));
}

/// A bare type alias in a payload expands to its definition, at top level
/// and in a local data declaration
#[test]
fn test_payload_type_alias_expands() {
    let source = "type Name = Int ;\ndata P = P Name ;\nmatch P 3 with | P n -> n + 1";
    let program = parlang::parse_program(source).expect("Parse failed");
    assert_eq!(parlang::typecheck_program(&program), Ok(parlang::Type::Int));
    let local = "type Flag = Bool in data Q = Q Flag in match Q true with | Q b -> b";
    let expr = parse(local).expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), Ok(parlang::Type::Bool));
}

/// A local data type shadowing an alias of the same name keeps its
/// recursive fields
#[test]
fn test_payload_local_data_shadows_alias() {
    let source = "type T = Int in data T = Leaf | Node T T in \
                  match Node Leaf Leaf with | Leaf -> 0 | Node l r -> 1";
    let expr = parse(source).expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), Ok(parlang::Type::Int));
}

/// A type alias applied to type arguments in a payload is rejected
#[test]
fn test_payload_applied_type_alias_is_error() {
    let source = "type Name = Int ;\ndata P = P (Name Int) ;\n0";
    let program = parlang::parse_program(source).expect("Parse failed");
    assert_eq!(
        parlang::typecheck_program(&program),
        Err(parlang::TypeError::TypeAliasInDataPayload(
            "Name".to_string()
        ))
    );
}

/// Expected error for a payload type variable that is not a declared parameter
fn undeclared_payload_var(var: &str, data: &str) -> Result<parlang::Type, parlang::TypeError> {
    Err(parlang::TypeError::UndeclaredTypeVariable {
        var: var.to_string(),
        data: data.to_string(),
    })
}

/// A payload type variable must be a declared parameter of its data type
#[test]
fn test_payload_undeclared_type_variable_is_error() {
    let program = parlang::parse_program("data T = A a ;\n0").expect("Parse failed");
    assert_eq!(
        parlang::typecheck_program(&program),
        undeclared_payload_var("a", "T")
    );
    let expr = parse("data T = A a in 0").expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), undeclared_payload_var("a", "T"));
    let expr = parse("data T a = A a b in 0").expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), undeclared_payload_var("b", "T"));
    let expr = parse("data T a = A a in 0").expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), Ok(parlang::Type::Int));
}

/// An undeclared applied head or a variable inside a function field is rejected
#[test]
fn test_payload_undeclared_type_variable_head_is_error() {
    let program = parlang::parse_program("data T = A (f Int) ;\n0").expect("Parse failed");
    assert_eq!(
        parlang::typecheck_program(&program),
        undeclared_payload_var("f", "T")
    );
    let source = "data T = A Int ;\ndata U = B (T -> x) ;\n0";
    let program = parlang::parse_program(source).expect("Parse failed");
    assert_eq!(
        parlang::typecheck_program(&program),
        undeclared_payload_var("x", "U")
    );
}

/// Self and mutual recursion are accepted; `in` forward references are not
#[test]
fn test_payload_recursion_and_forward_reference() {
    let expr = parse("data List a = Nil | Cons a (List a) in 0").expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), Ok(parlang::Type::Int));
    let source = "data Tree a = Leaf | Node (Forest a) ;\n\
                  data Forest a = FNil | FCons (Tree a) (Forest a) ;\n0";
    let program = parlang::parse_program(source).expect("Parse failed");
    assert_eq!(parlang::typecheck_program(&program), Ok(parlang::Type::Int));
    let expr = parse("data A = MkA B in data B = MkB in 0").expect("Parse failed");
    assert_eq!(parlang::typecheck(&expr), unknown_payload_type("B"));
}

/// Declarations shared by the higher-kinded tests below
const HKT_DECLS: &str = "data Option a = None | Some a ;\n\
                         data List a = Nil | Cons a (List a) ;\n\
                         data Wrap f a = MkWrap (f a) ;\n\
                         let unwrap = fun w -> match w with | MkWrap x -> x ;\n";

/// A higher-kinded parameter accepts partially applied constructors
#[test]
fn test_hkt_wrap_types_option_and_list() {
    let source = format!("{HKT_DECLS}unwrap (MkWrap (Some 1))");
    let program = parlang::parse_program(&source).expect("Parse failed");
    let option_int = parlang::Type::SumType("Option".to_string(), vec![parlang::Type::Int]);
    assert_eq!(parlang::typecheck_program(&program), Ok(option_int));
    let source = format!("{HKT_DECLS}MkWrap (Cons 1 Nil)");
    let program = parlang::parse_program(&source).expect("Parse failed");
    let wrapped = parlang::typecheck_program(&program).expect("Type error");
    let list = parlang::Type::SumType("List".to_string(), vec![]);
    let expected = parlang::Type::SumType("Wrap".to_string(), vec![list, parlang::Type::Int]);
    assert_eq!(wrapped, expected);
    assert_eq!(wrapped.to_string(), "Wrap List Int");
}

/// The surface evaluator runs the higher-kinded example
#[test]
fn test_hkt_wrap_evaluates() {
    let source = format!("{HKT_DECLS}unwrap (MkWrap (Some 1))");
    let program = parlang::parse_program(&source).expect("Parse failed");
    let value = parlang::eval_program(&program, &Environment::new()).expect("Eval failed");
    assert_eq!(value.to_string(), "Some(1)");
}

/// Fix and Compose infer higher-kinded parameters
#[test]
fn test_hkt_fix_and_compose_declarations() {
    let source = "data Fix f = In (f (Fix f)) ;\n\
                  data Compose f g a = MkCompose (f (g a)) ;\n0";
    let program = parlang::parse_program(source).expect("Parse failed");
    assert_eq!(parlang::typecheck_program(&program), Ok(parlang::Type::Int));
}

/// Ill-kinded declarations and annotations are kind errors
#[test]
fn test_hkt_kind_errors() {
    let program =
        parlang::parse_program("data Bad f = MkBad (f Int) (f) ;\n0").expect("Parse failed");
    assert_eq!(
        parlang::typecheck_program(&program),
        Err(parlang::TypeError::KindMismatch(
            "f".to_string(),
            "*".to_string(),
            "* -> *".to_string()
        ))
    );
    let source = "data Wrap f a = MkWrap (f a) ;\nfun (w : Wrap Int Int) -> w";
    let program = parlang::parse_program(source).expect("Parse failed");
    assert_eq!(
        parlang::typecheck_program(&program),
        Err(parlang::TypeError::KindMismatch(
            "Int".to_string(),
            "* -> *".to_string(),
            "*".to_string()
        ))
    );
}
