#![recursion_limit = "512"]

/// `ParLang`: A small ML-alike functional language written in Rust
///
/// This library provides:
/// - AST definitions for the language
/// - Parser using the combine parser combinator library
/// - Evaluator/interpreter for executing programs
/// - Mandatory Hindley-Milner (Algorithm W) type inference, run before evaluation
///
/// # Example
///
/// ```
/// use parlang::{eval, parse_expr, Environment};
///
/// let program = "let x = 42 in x + 1";
/// let expr = parse_expr(program).expect("Parse error");
/// let env = Environment::new();
/// let result = eval(&expr, &env).expect("Evaluation error");
/// println!("Result: {}", result); // prints "Result: 43"
/// ```
///
/// # Type Checking Example
///
/// ```
/// use parlang::{parse_expr, typecheck};
///
/// let program = "fun x -> x + 1";
/// let expr = parse_expr(program).expect("Parse error");
/// let ty = typecheck(&expr).expect("Type error");
/// println!("Type: {}", ty); // prints "Type: Int -> Int"
/// ```
pub mod ast;
pub mod depth;
mod derive;
pub mod dictionary;
pub mod dot;
pub mod elaborate;
pub mod eval;
pub mod fixity;
mod kind_check;
pub mod match_coverage;
pub mod modules;
pub mod output;
pub mod parser;
pub mod pipeline;
pub mod typechecker;
pub mod typed_ast;
pub mod types;

// Re-export commonly used types and functions
pub use ast::{
    BinOp, Decl, ExportItem, Expr, ImportDecl, ImportItem, ImportList, Members, Program,
    StringNames,
};
pub use dot::{program_to_dot, typed_program_to_dot};
pub use elaborate::{check_elaborated, elaborate_program, ElabError, Elaborated};
pub use eval::{
    eval, eval_program, eval_program_with_env, eval_program_with_env_and_fuel,
    eval_program_with_fuel, extend_env_with_program, extract_bindings, run_on_evaluator_stack,
    Environment, EvalError, EvaluatorStackError, Value, EVALUATOR_STACK_SIZE,
};
pub use parser::{parse_expr, parse_program, parse_program_with_fixities};
pub use typechecker::{
    typecheck, typecheck_program, typecheck_program_typed, typecheck_program_typed_with_env,
    typecheck_program_with_env, typecheck_typed, TypeEnv, TypeError,
};
pub use typed_ast::{
    typed_program_to_text, TypedDecl, TypedExpr, TypedExprKind, TypedMatchArm, TypedPattern,
    TypedPatternKind, TypedProgram,
};
pub use types::{Constraint, Type, TypeScheme, TypeVar};
