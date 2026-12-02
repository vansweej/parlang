//! Operator fixity: associativity and precedence of infix operators, and
//! resolution of a flat infix chain into a nested expression tree.
//!
//! The parser reads `e0 op1 e1 op2 e2` as a flat chain and hands it to
//! [`resolve_infix`], which applies the Haskell 2010 fixity-resolution rule
//! using a [`FixityTable`]. Built-in operators have fixed fixities; every
//! other operator defaults to [`Fixity::DEFAULT`] (`infixl 9`).

use std::collections::HashMap;
use std::fmt;
use std::iter::Peekable;
use std::vec::IntoIter;

use crate::ast::{BinOp, Expr};

/// Associativity of an infix operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Assoc {
    /// `infixl`: `a op b op c` is `(a op b) op c`.
    Left,
    /// `infixr`: `a op b op c` is `a op (b op c)`.
    Right,
    /// `infix`: `a op b op c` is an error.
    NonAssoc,
}

/// Associativity and precedence (0 to 9, higher binds tighter) of an operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fixity {
    /// How a chain of operators of this precedence groups.
    pub assoc: Assoc,
    /// Binding strength; function application binds tighter than any level.
    pub prec: u8,
}

impl Fixity {
    /// Fixity of an operator without a declaration: `infixl 9`.
    pub const DEFAULT: Fixity = Fixity {
        assoc: Assoc::Left,
        prec: 9,
    };
}

/// An operator occurrence in an infix chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InfixOp {
    /// One of the reserved built-in operators, kept as an `Expr::BinOp` node.
    Builtin(BinOp),
    /// A user-defined symbolic operator or a backtick-quoted identifier,
    /// applied as a curried function.
    User(String),
}

impl InfixOp {
    /// The source spelling of the operator, used in error messages.
    pub fn symbol(&self) -> String {
        match self {
            InfixOp::Builtin(op) => op.to_string(),
            InfixOp::User(name) => name.clone(),
        }
    }
}

/// Fixed fixity of a built-in operator: `*` and `/` are `infixl 7`, `+` and
/// `-` are `infixl 6`, and the six comparisons are `infix 4`.
pub fn builtin_fixity(op: BinOp) -> Fixity {
    match op {
        BinOp::Mul | BinOp::Div => Fixity {
            assoc: Assoc::Left,
            prec: 7,
        },
        BinOp::Add | BinOp::Sub => Fixity {
            assoc: Assoc::Left,
            prec: 6,
        },
        BinOp::Eq | BinOp::Neq | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => Fixity {
            assoc: Assoc::NonAssoc,
            prec: 4,
        },
    }
}

/// Fixities of user operators; built-in operators always use [`builtin_fixity`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FixityTable {
    user: HashMap<String, Fixity>,
}

impl FixityTable {
    /// Record the fixity of a user operator, returning any previous entry.
    pub fn insert(&mut self, name: impl Into<String>, fixity: Fixity) -> Option<Fixity> {
        self.user.insert(name.into(), fixity)
    }

    /// The fixity of `op`: fixed for built-ins, otherwise the recorded
    /// fixity or [`Fixity::DEFAULT`].
    pub fn lookup(&self, op: &InfixOp) -> Fixity {
        match op {
            InfixOp::Builtin(builtin) => builtin_fixity(*builtin),
            InfixOp::User(name) => self.user.get(name).copied().unwrap_or(Fixity::DEFAULT),
        }
    }
}

/// The fixity table the parser resolves infix chains with.
///
/// Extension point for fixity declarations: today it always returns an empty
/// [`FixityTable`], so every user operator is `infixl 9`. Fixity
/// declarations will make it return the declarations of the program being
/// parsed (expected direction: a table installed by a two-pass
/// `parse_program`); callers must not assume the table is empty.
pub fn current_fixities() -> FixityTable {
    FixityTable::default()
}

/// Error produced when an infix chain cannot be resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixityError {
    /// Two adjacent operators share a precedence but not a common left or
    /// right associativity, as in `a < b < c`.
    AssociativityConflict {
        /// Spelling of the operator on the left.
        left: String,
        /// Spelling of the operator on the right.
        right: String,
    },
}

impl fmt::Display for FixityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FixityError::AssociativityConflict { left, right } => write!(
                f,
                "cannot mix operators '{left}' and '{right}' of equal precedence without a shared associativity; add parentheses"
            ),
        }
    }
}

impl std::error::Error for FixityError {}

/// Remaining `(operator, operand)` pairs of a chain being resolved.
type Chain = Peekable<IntoIter<(InfixOp, Expr)>>;

/// Resolve the flat infix chain `first op1 e1 op2 e2` into a nested
/// expression, following the Haskell 2010 fixity-resolution rule.
///
/// Built-in operators become `Expr::BinOp` nodes; a user operator `op`
/// becomes `App(App(Var(op), left), right)`.
///
/// # Errors
///
/// Returns [`FixityError::AssociativityConflict`] when two adjacent
/// operators of equal precedence are not both left- or both
/// right-associative.
pub fn resolve_infix(
    table: &FixityTable,
    first: Expr,
    rest: Vec<(InfixOp, Expr)>,
) -> Result<Expr, FixityError> {
    let mut chain = rest.into_iter().peekable();
    climb(table, None, first, &mut chain)
}

/// Extend `acc` with every following operator that binds tighter than
/// `outer`, the operator to the left of `acc` (if any).
///
/// # Errors
///
/// Returns [`FixityError::AssociativityConflict`] as described on
/// [`resolve_infix`].
fn climb(
    table: &FixityTable,
    outer: Option<&(Fixity, String)>,
    mut acc: Expr,
    chain: &mut Chain,
) -> Result<Expr, FixityError> {
    while let Some((next_op, _)) = chain.peek() {
        let next = table.lookup(next_op);
        if let Some((outer_fixity, outer_symbol)) = outer {
            let same_prec = outer_fixity.prec == next.prec;
            if same_prec && (outer_fixity.assoc != next.assoc || next.assoc == Assoc::NonAssoc) {
                return Err(FixityError::AssociativityConflict {
                    left: outer_symbol.clone(),
                    right: next_op.symbol(),
                });
            }
            if outer_fixity.prec > next.prec || (same_prec && next.assoc == Assoc::Left) {
                return Ok(acc);
            }
        }
        let Some((op, operand)) = chain.next() else {
            break;
        };
        let here = (next, op.symbol());
        let right = climb(table, Some(&here), operand, chain)?;
        acc = apply_operator(op, acc, right);
    }
    Ok(acc)
}

/// Build the node for `left op right`.
fn apply_operator(op: InfixOp, left: Expr, right: Expr) -> Expr {
    match op {
        InfixOp::Builtin(builtin) => Expr::BinOp(builtin, Box::new(left), Box::new(right)),
        InfixOp::User(name) => Expr::App(
            Box::new(Expr::App(Box::new(Expr::Var(name)), Box::new(left))),
            Box::new(right),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(name: &str) -> Expr {
        Expr::Var(name.to_string())
    }

    fn builtin(op: BinOp, left: Expr, right: Expr) -> Expr {
        Expr::BinOp(op, Box::new(left), Box::new(right))
    }

    fn user(symbol: &str, left: Expr, right: Expr) -> Expr {
        Expr::App(
            Box::new(Expr::App(Box::new(leaf(symbol)), Box::new(left))),
            Box::new(right),
        )
    }

    fn user_op(symbol: &str) -> InfixOp {
        InfixOp::User(symbol.to_string())
    }

    #[test]
    fn no_operators_returns_operand() {
        let table = current_fixities();
        assert_eq!(resolve_infix(&table, leaf("a"), Vec::new()), Ok(leaf("a")));
    }

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        let chain = vec![
            (InfixOp::Builtin(BinOp::Add), leaf("b")),
            (InfixOp::Builtin(BinOp::Mul), leaf("c")),
        ];
        let expected = builtin(
            BinOp::Add,
            leaf("a"),
            builtin(BinOp::Mul, leaf("b"), leaf("c")),
        );
        assert_eq!(
            resolve_infix(&current_fixities(), leaf("a"), chain),
            Ok(expected)
        );
    }

    #[test]
    fn subtraction_is_left_associative() {
        let chain = vec![
            (InfixOp::Builtin(BinOp::Sub), leaf("b")),
            (InfixOp::Builtin(BinOp::Add), leaf("c")),
        ];
        let expected = builtin(
            BinOp::Add,
            builtin(BinOp::Sub, leaf("a"), leaf("b")),
            leaf("c"),
        );
        assert_eq!(
            resolve_infix(&current_fixities(), leaf("a"), chain),
            Ok(expected)
        );
    }

    #[test]
    fn comparisons_do_not_chain() {
        let chain = vec![
            (InfixOp::Builtin(BinOp::Lt), leaf("b")),
            (InfixOp::Builtin(BinOp::Lt), leaf("c")),
        ];
        let result = resolve_infix(&current_fixities(), leaf("a"), chain);
        assert!(
            matches!(result, Err(FixityError::AssociativityConflict { .. })),
            "{result:?}"
        );
    }

    #[test]
    fn user_operator_defaults_to_infixl_9() {
        let table = current_fixities();
        let mixed = vec![
            (InfixOp::Builtin(BinOp::Add), leaf("b")),
            (user_op("<+>"), leaf("c")),
        ];
        let tighter = builtin(BinOp::Add, leaf("a"), user("<+>", leaf("b"), leaf("c")));
        assert_eq!(resolve_infix(&table, leaf("a"), mixed), Ok(tighter));
        let repeated = vec![(user_op("<+>"), leaf("b")), (user_op("<+>"), leaf("c"))];
        let nested = user("<+>", user("<+>", leaf("a"), leaf("b")), leaf("c"));
        assert_eq!(resolve_infix(&table, leaf("a"), repeated), Ok(nested));
    }

    #[test]
    fn declared_right_associative_operator() {
        let mut table = FixityTable::default();
        let fixity = Fixity {
            assoc: Assoc::Right,
            prec: 8,
        };
        assert_eq!(table.insert("^^", fixity), None);
        assert_eq!(table.lookup(&user_op("^^")), fixity);
        let chain = vec![(user_op("^^"), leaf("b")), (user_op("^^"), leaf("c"))];
        let expected = user("^^", leaf("a"), user("^^", leaf("b"), leaf("c")));
        assert_eq!(resolve_infix(&table, leaf("a"), chain), Ok(expected));
    }

    #[test]
    fn mixed_associativity_at_equal_precedence_is_an_error() {
        let mut table = FixityTable::default();
        table.insert(
            "++",
            Fixity {
                assoc: Assoc::Right,
                prec: 6,
            },
        );
        let chain = vec![
            (InfixOp::Builtin(BinOp::Add), leaf("b")),
            (user_op("++"), leaf("c")),
        ];
        let result = resolve_infix(&table, leaf("a"), chain);
        assert!(
            matches!(result, Err(FixityError::AssociativityConflict { .. })),
            "{result:?}"
        );
    }

    #[test]
    fn conflict_error_names_both_operators() {
        let mut table = FixityTable::default();
        table.insert(
            "@@",
            Fixity {
                assoc: Assoc::NonAssoc,
                prec: 5,
            },
        );
        let chain = vec![(user_op("@@"), leaf("b")), (user_op("@@"), leaf("c"))];
        let conflict = FixityError::AssociativityConflict {
            left: "@@".to_string(),
            right: "@@".to_string(),
        };
        assert!(conflict.to_string().contains("'@@'"));
        assert_eq!(resolve_infix(&table, leaf("a"), chain), Err(conflict));
    }
}
