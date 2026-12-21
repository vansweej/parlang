//! Nesting-depth limits that keep deeply nested input from exhausting the
//! stack of the recursive front-end passes.
//!
//! The parser counts open expression, pattern, type and block-comment
//! levels while it parses (see [`MAX_PARSE_NESTING`]); after a successful
//! parse,
//! [`check_program_depth`] measures the finished tree iteratively against
//! [`MAX_AST_DEPTH`]. Flat syntax such as string literals, operator chains
//! and applications builds deep trees without parser recursion, which is
//! why both limits exist.

use crate::ast::{Decl, Expr, Program};
use crate::modules::{program_exprs, subexprs};

/// Most expression levels the parser keeps open at once.
///
/// Every operand, parenthesised expression and keyword expression (`let`,
/// `if`, `fun`, `match`, `do`) opens one level while it is parsed, as do
/// every nested pattern, parenthesised type, `->` arrow and nested block
/// comment, and they all count together. `N` parentheses around `1` open `N + 1`
/// levels, so 999 parse and 1000 fail. In `(1 + (1 + ... 1))` the left
/// operand of each level closes before the next parenthesis opens.
pub const MAX_PARSE_NESTING: usize = 1_000;

/// Deepest expression tree a parse may produce; a leaf has depth 1.
pub const MAX_AST_DEPTH: usize = 10_000;

/// The error text for a parse past [`MAX_PARSE_NESTING`] levels.
pub fn nesting_error() -> String {
    format!("Parse error: nesting depth limit of {MAX_PARSE_NESTING} exceeded")
}

/// The error text for a tree deeper than [`MAX_AST_DEPTH`].
pub fn depth_error() -> String {
    format!("Parse error: expression depth limit of {MAX_AST_DEPTH} exceeded")
}

/// The depth of `expr`: 1 for a leaf, measured without recursion.
pub fn expr_depth(expr: &Expr) -> usize {
    deepest(vec![expr])
}

/// The depth of the deepest expression in `program` (0 when it has none),
/// measured without recursion.
pub fn program_depth(program: &Program) -> usize {
    deepest(program_exprs(program))
}

/// Accept `program` when no expression in it is deeper than
/// [`MAX_AST_DEPTH`].
///
/// # Errors
///
/// Returns [`depth_error`] for a deeper program, which is taken apart
/// without recursion first so that freeing it cannot exhaust the stack.
pub fn check_program_depth(program: Program) -> Result<Program, String> {
    if program_depth(&program) <= MAX_AST_DEPTH {
        return Ok(program);
    }
    let mut roots: Vec<Expr> = program.body.into_iter().collect();
    for decl in program.decls {
        match decl {
            Decl::Let { value, .. } => roots.push(value),
            Decl::Instance { methods, .. } => {
                roots.extend(methods.into_iter().map(|(_, method)| method));
            }
            _ => {}
        }
    }
    dismantle(roots);
    Err(depth_error())
}

/// The greatest depth below `roots`, each of which has depth 1.
fn deepest(roots: Vec<&Expr>) -> usize {
    let mut max_depth = 0;
    let mut pending: Vec<(&Expr, usize)> = roots.into_iter().map(|root| (root, 1)).collect();
    while let Some((expr, depth)) = pending.pop() {
        max_depth = max_depth.max(depth);
        let below = depth.saturating_add(1);
        pending.extend(subexprs(expr).into_iter().map(|sub| (sub, below)));
    }
    max_depth
}

/// Drop `pending` and everything below it without recursion.
fn dismantle(mut pending: Vec<Expr>) {
    while let Some(mut expr) = pending.pop() {
        take_children(&mut expr, &mut pending);
    }
}

/// Move the direct subexpressions of `expr` into `out`, leaving cheap
/// leaves behind.
fn take_children(expr: &mut Expr, out: &mut Vec<Expr>) {
    match expr {
        Expr::Int(_) | Expr::Bool(_) | Expr::Char(_) | Expr::Float(_) | Expr::Var(_) => {}
        Expr::BinOp(_, left, right) | Expr::App(left, right) | Expr::Let(_, _, left, right) => {
            out.push(take(left));
            out.push(take(right));
        }
        Expr::If(cond, then_branch, else_branch) => {
            out.push(take(cond));
            out.push(take(then_branch));
            out.push(take(else_branch));
        }
        Expr::Fun(_, _, inner)
        | Expr::Rec(_, inner)
        | Expr::Neg(inner)
        | Expr::TupleProj(inner, _)
        | Expr::TypeAlias(_, _, inner)
        | Expr::FieldAccess(inner, _)
        | Expr::TypeDef { body: inner, .. } => out.push(take(inner)),
        Expr::Match(scrutinee, arms) => {
            out.push(take(scrutinee));
            out.extend(std::mem::take(arms).into_iter().map(|(_, arm)| arm));
        }
        Expr::Tuple(items) | Expr::Constructor(_, items) => out.append(items),
        Expr::Record(fields) => {
            out.extend(std::mem::take(fields).into_iter().map(|(_, field)| field));
        }
    }
}

/// Replace `slot` with a leaf and return its previous content.
fn take(slot: &mut Expr) -> Expr {
    std::mem::replace(slot, Expr::Int(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{BinOp, Pattern, TypeAnnotation, TypeExpr};

    /// Run `f` on a thread with a 64 MiB stack; deep test trees drop recursively.
    fn on_big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap()
    }

    /// The left-nested chain `1 + 1 + ...` with `terms` operands.
    fn left_spine(terms: usize) -> Expr {
        (1..terms).fold(Expr::Int(1), |acc, _| {
            Expr::BinOp(BinOp::Add, Box::new(acc), Box::new(Expr::Int(1)))
        })
    }

    /// The `Cons` spine a string literal of `len` characters desugars to.
    fn cons_spine(len: usize) -> Expr {
        (0..len).fold(Expr::Constructor("Nil".to_string(), vec![]), |rest, _| {
            Expr::Constructor("Cons".to_string(), vec![Expr::Char('a'), rest])
        })
    }

    #[test]
    fn leaf_and_empty_program_depths() {
        assert_eq!(expr_depth(&Expr::Int(1)), 1);
        assert_eq!(program_depth(&Program::default()), 0);
    }

    #[test]
    fn left_spine_depth_counts_every_operand() {
        let depth = on_big_stack(|| expr_depth(&left_spine(5_000)));
        assert_eq!(depth, 5_000);
    }

    #[test]
    fn program_at_the_depth_limit_is_accepted() {
        let accepted = on_big_stack(|| {
            let program = Program {
                body: Some(left_spine(MAX_AST_DEPTH)),
                ..Program::default()
            };
            check_program_depth(program).is_ok()
        });
        assert!(accepted);
    }

    #[test]
    fn string_shaped_spine_past_the_limit_is_rejected() {
        let (depth, result) = on_big_stack(|| {
            let program = Program {
                body: Some(cons_spine(20_000)),
                ..Program::default()
            };
            let depth = program_depth(&program);
            (depth, check_program_depth(program).map(|_| ()))
        });
        assert_eq!(depth, 20_001);
        assert_eq!(result, Err(depth_error()));
        assert_eq!(
            depth_error(),
            "Parse error: expression depth limit of 10000 exceeded"
        );
    }

    /// Wrap `inner` in the expression kind picked by `step`, cycling
    /// through every kind that `take_children` takes apart.
    fn wrap(inner: Expr, step: usize) -> Expr {
        let leaf = || Box::new(Expr::Int(1));
        match step % 15 {
            0 => Expr::BinOp(BinOp::Add, Box::new(inner), leaf()),
            1 => Expr::App(Box::new(inner), leaf()),
            2 => Expr::Let("x".to_string(), None, Box::new(inner), leaf()),
            3 => Expr::If(Box::new(inner), leaf(), leaf()),
            4 => Expr::Fun("x".to_string(), None, Box::new(inner)),
            5 => Expr::Rec("f".to_string(), Box::new(inner)),
            6 => Expr::Neg(Box::new(inner)),
            7 => Expr::TupleProj(Box::new(inner), 0),
            8 => Expr::TypeAlias("T".to_string(), TypeExpr::Int, Box::new(inner)),
            9 => Expr::FieldAccess(Box::new(inner), "f".to_string()),
            10 => Expr::TypeDef {
                name: "T".to_string(),
                type_params: vec![],
                constructors: vec![],
                body: Box::new(inner),
            },
            11 => Expr::Match(Box::new(inner), vec![(Pattern::Wildcard, Expr::Int(1))]),
            12 => Expr::Match(leaf(), vec![(Pattern::Wildcard, inner)]),
            13 => Expr::Record(vec![("f".to_string(), inner)]),
            _ => Expr::Tuple(vec![inner, Expr::Char('c')]),
        }
    }

    /// A chain of `levels` `wrap` layers around a leaf; its depth is `levels + 1`.
    fn mixed_spine(levels: usize) -> Expr {
        (0..levels).fold(Expr::Int(1), wrap)
    }

    /// Build a program with `build` on a big stack and return its depth and
    /// the `check_program_depth` verdict.
    fn depth_and_check(build: fn() -> Program) -> (usize, Result<(), String>) {
        on_big_stack(move || {
            let program = build();
            let depth = program_depth(&program);
            (depth, check_program_depth(program).map(|_| ()))
        })
    }

    #[test]
    fn mixed_spine_past_the_limit_is_rejected() {
        let (depth, result) = depth_and_check(|| {
            let body = Some(mixed_spine(15_000));
            Program {
                body,
                ..Program::default()
            }
        });
        assert_eq!(depth, 15_001);
        assert_eq!(result, Err(depth_error()));
    }

    #[test]
    fn over_deep_let_declaration_is_rejected() {
        let (depth, result) = depth_and_check(|| {
            let deep = Decl::Let {
                name: "deep".to_string(),
                ty_ann: None,
                value: mixed_spine(15_000),
                doc: None,
            };
            let header = Decl::Module { exports: vec![] };
            Program {
                decls: vec![header, deep],
                body: Some(Expr::Int(1)),
                ..Program::default()
            }
        });
        assert_eq!(depth, 15_001);
        assert_eq!(result, Err(depth_error()));
    }

    #[test]
    fn over_deep_instance_method_is_rejected() {
        let (depth, result) = depth_and_check(|| {
            let deep = Decl::Instance {
                class: "Show".to_string(),
                context: vec![],
                head: TypeAnnotation::Concrete("Int".to_string()),
                methods: vec![("show".to_string(), mixed_spine(15_000))],
                doc: None,
            };
            Program {
                decls: vec![deep],
                ..Program::default()
            }
        });
        assert_eq!(depth, 15_001);
        assert_eq!(result, Err(depth_error()));
    }
}
