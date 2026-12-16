//! Operator fixity: associativity and precedence of infix operators, and
//! resolution of a flat infix chain into a nested expression tree.
//!
//! The parser reads `e0 op1 e1 op2 e2` as a flat chain and hands it to
//! [`resolve_infix`], which applies the Haskell 2010 fixity-resolution rule
//! using a [`FixityTable`]. Built-in operators have fixed fixities; every
//! other operator defaults to [`Fixity::DEFAULT`] (`infixl 9`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::iter::Peekable;
use std::vec::IntoIter;

use crate::ast::{BinOp, Expr};
use crate::depth::MAX_PARSE_NESTING;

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
    /// Function composition `f . g`, written as a `.` immediately followed by
    /// whitespace. Its fixity is fixed at [`COMPOSITION_FIXITY`].
    Compose,
}

impl InfixOp {
    /// The source spelling of the operator, used in error messages.
    pub fn symbol(&self) -> String {
        match self {
            InfixOp::Builtin(op) => op.to_string(),
            InfixOp::User(name) => name.clone(),
            InfixOp::Compose => ".".to_string(),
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

/// Fixed fixity of the composition operator `.`: `infixr 9`, as in Haskell.
/// Like a built-in fixity it cannot be redeclared.
pub const COMPOSITION_FIXITY: Fixity = Fixity {
    assoc: Assoc::Right,
    prec: 9,
};

/// Outer function parameter `$compose_f` of [`compose_function`].
const COMPOSE_OUTER_PARAM: &str = "$compose_f";

/// Inner function parameter `$compose_g` of [`compose_function`].
const COMPOSE_INNER_PARAM: &str = "$compose_g";

/// Argument parameter `$compose_x` of [`compose_function`].
const COMPOSE_ARG_PARAM: &str = "$compose_x";

/// The closed composition combinator
/// `fun $compose_f -> fun $compose_g -> fun $compose_x -> $compose_f ($compose_g $compose_x)`.
/// The `$` prefix makes the parameters unwritable in source programs, so
/// the operands of `f . g` can never be captured.
pub fn compose_function() -> Expr {
    let var = |name: &str| Expr::Var(name.to_string());
    let lambda = |param: &str, body: Expr| Expr::Fun(param.to_string(), None, Box::new(body));
    let inner = Expr::App(
        Box::new(var(COMPOSE_INNER_PARAM)),
        Box::new(var(COMPOSE_ARG_PARAM)),
    );
    let body = Expr::App(Box::new(var(COMPOSE_OUTER_PARAM)), Box::new(inner));
    lambda(
        COMPOSE_OUTER_PARAM,
        lambda(COMPOSE_INNER_PARAM, lambda(COMPOSE_ARG_PARAM, body)),
    )
}

/// Whether `expr` is exactly the combinator built by [`compose_function`].
pub fn is_compose_function(expr: &Expr) -> bool {
    *expr == compose_function()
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
            InfixOp::Compose => COMPOSITION_FIXITY,
        }
    }

    /// Whether no user operator has a recorded fixity.
    pub fn is_empty(&self) -> bool {
        self.user.is_empty()
    }

    /// The recorded `(name, fixity)` pairs, in unspecified order.
    pub fn entries(&self) -> impl Iterator<Item = (&str, Fixity)> + '_ {
        self.user
            .iter()
            .map(|(name, fixity)| (name.as_str(), *fixity))
    }

    /// Copy every entry of `other` into `self`; entries of `other` win.
    pub fn extend_from(&mut self, other: &FixityTable) {
        let copied = other
            .user
            .iter()
            .map(|(name, fixity)| (name.clone(), *fixity));
        self.user.extend(copied);
    }
}

/// The fixity table the parser resolves infix chains with.
///
/// Outside [`with_parse_state`] the table is empty, so every user operator
/// is `infixl 9`. Callers must not assume the table is empty.
pub fn current_fixities() -> FixityTable {
    STATE.with(|state| state.borrow().table.clone())
}

/// Open one nesting level (expression, pattern, type or block comment).
///
/// Returns `false` without opening when [`MAX_PARSE_NESTING`] levels are
/// already open, or once any entry was refused, and records the refusal so
/// that backtracking cannot hide it.
pub(crate) fn enter_nesting() -> bool {
    STATE.with(|state| {
        let mut current = state.borrow_mut();
        if current.flags.too_deep {
            return false;
        }
        if current.depth >= MAX_PARSE_NESTING {
            current.flags.too_deep = true;
            return false;
        }
        current.depth = current.depth.saturating_add(1);
        true
    })
}

/// Close a level opened by [`enter_nesting`].
pub(crate) fn leave_nesting() {
    STATE.with(|state| {
        let mut current = state.borrow_mut();
        current.depth = current.depth.saturating_sub(1);
    });
}

/// Whether the current parse refused an entry at [`MAX_PARSE_NESTING`].
pub(crate) fn nesting_exceeded() -> bool {
    STATE.with(|state| state.borrow().flags.too_deep)
}

/// Record that the parser refused an infix chain as too long.
pub(crate) fn record_depth_exceeded() {
    STATE.with(|state| state.borrow_mut().flags.too_long = true);
}

/// Whether the current parse refused an infix chain as too long.
pub(crate) fn depth_exceeded() -> bool {
    STATE.with(|state| state.borrow().flags.too_long)
}

/// Sticky flags recording refusals during the current parse.
#[derive(Debug, Default)]
struct DepthFlags {
    /// Set once an entry was refused at [`MAX_PARSE_NESTING`]; never
    /// cleared while this state is installed.
    too_deep: bool,
    /// Set once the parser met an infix chain too long to resolve.
    too_long: bool,
}

/// Parser state that infix resolution reads on the current thread.
#[derive(Debug, Default)]
struct ParseState {
    /// Fixities of user operators.
    table: FixityTable,
    /// When `true`, [`tolerate`] swallows resolution errors.
    lenient: bool,
    /// Set when [`tolerate`] swallowed an error in lenient mode.
    suppressed: bool,
    /// Expression levels currently open.
    depth: usize,
    /// Sticky refusal flags.
    flags: DepthFlags,
}

thread_local! {
    /// The installed parse state; strict with an empty table by default.
    static STATE: RefCell<ParseState> = RefCell::new(ParseState::default());
}

/// Restores the previous [`ParseState`] on drop, including during unwinding.
struct StateGuard {
    /// The state that was installed before this guard.
    previous: ParseState,
}

impl Drop for StateGuard {
    fn drop(&mut self) {
        let previous = std::mem::take(&mut self.previous);
        STATE.with(|state| *state.borrow_mut() = previous);
    }
}

/// Run `f` with `table` installed, in lenient mode when `lenient` is `true`.
///
/// Returns the result of `f` and whether [`tolerate`] suppressed any error
/// during `f`. The previous state is restored afterwards, even if `f`
/// panics.
pub fn with_parse_state<R>(table: FixityTable, lenient: bool, f: impl FnOnce() -> R) -> (R, bool) {
    let installed = ParseState {
        table,
        lenient,
        suppressed: false,
        depth: 0,
        flags: DepthFlags::default(),
    };
    let previous = STATE.with(|state| state.replace(installed));
    let guard = StateGuard { previous };
    let result = f();
    let suppressed = STATE.with(|state| state.borrow().suppressed);
    drop(guard);
    (result, suppressed)
}

/// Resolve a fixity failure according to the installed mode.
///
/// # Errors
///
/// Returns `err` unchanged in strict mode. In lenient mode it records the
/// suppression and returns a placeholder empty `Expr::Tuple` instead.
pub fn tolerate<E>(err: E) -> Result<Expr, E> {
    let lenient = STATE.with(|state| {
        let mut current = state.borrow_mut();
        if current.lenient {
            current.suppressed = true;
        }
        current.lenient
    });
    if lenient {
        drop(err);
        Ok(Expr::Tuple(Vec::new()))
    } else {
        Err(err)
    }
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

/// An operand of an infix chain, possibly preceded by a prefix `-`.
#[derive(Debug, Clone, PartialEq)]
pub struct Operand {
    /// Whether a prefix negation sign precedes the operand.
    pub negated: bool,
    /// The application-level operand expression.
    pub expr: Expr,
}

impl Operand {
    /// An operand without a negation sign.
    pub fn plain(expr: Expr) -> Operand {
        Operand {
            negated: false,
            expr,
        }
    }
}

/// Remaining `(operator, operand)` pairs of a chain being resolved.
type Chain = Peekable<IntoIter<(InfixOp, Operand)>>;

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
    let signed = rest
        .into_iter()
        .map(|(op, expr)| (op, Operand::plain(expr)))
        .collect();
    resolve_signed(table, Operand::plain(first), signed)
}

/// Resolve a flat infix chain whose operands may carry a prefix `-`.
///
/// A negated operand absorbs exactly the following operators that bind
/// tighter than binary `-` (`infixl 6`) and becomes `Expr::Neg` of the
/// result, as in Haskell 2010: `- a * b - c` is `(- (a * b)) - c`. Unlike
/// Haskell, a negated operand may follow any operator.
///
/// # Errors
///
/// Returns [`FixityError::AssociativityConflict`] as described on
/// [`resolve_infix`]; a negation counts as the operator `-` there.
pub fn resolve_signed(
    table: &FixityTable,
    first: Operand,
    rest: Vec<(InfixOp, Operand)>,
) -> Result<Expr, FixityError> {
    let mut chain = rest.into_iter().peekable();
    climb_operand(table, None, first, &mut chain)
}

/// Resolve `operand` together with the following operators that bind
/// tighter than `outer`, applying a prefix negation at the precedence of
/// binary `-` first.
///
/// # Errors
///
/// Returns [`FixityError::AssociativityConflict`] as described on
/// [`resolve_infix`].
fn climb_operand(
    table: &FixityTable,
    outer: Option<&(Fixity, String)>,
    operand: Operand,
    chain: &mut Chain,
) -> Result<Expr, FixityError> {
    if !operand.negated {
        return climb(table, outer, operand.expr, chain);
    }
    let minus = (builtin_fixity(BinOp::Sub), BinOp::Sub.to_string());
    let negated = climb(table, Some(&minus), operand.expr, chain)?;
    climb(table, outer, Expr::Neg(Box::new(negated)), chain)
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
        let right = climb_operand(table, Some(&here), operand, chain)?;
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
        InfixOp::Compose => Expr::App(
            Box::new(Expr::App(Box::new(compose_function()), Box::new(left))),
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

    fn rightish() -> Fixity {
        Fixity {
            assoc: Assoc::Right,
            prec: 5,
        }
    }

    fn table_with(name: &str) -> FixityTable {
        let mut table = FixityTable::default();
        table.insert(name, rightish());
        table
    }

    #[test]
    fn with_parse_state_installs_and_restores() {
        let result = with_parse_state(table_with("++"), false, || {
            current_fixities().lookup(&user_op("++"))
        });
        assert_eq!(result, (rightish(), false));
        assert!(current_fixities().is_empty());
    }

    #[test]
    fn nested_parse_state_restores_outer() {
        let (outer, _) = with_parse_state(table_with("++"), false, || {
            let (inner, _) = with_parse_state(table_with("**"), false, || {
                current_fixities().lookup(&user_op("**"))
            });
            assert_eq!(inner, rightish());
            let table = current_fixities();
            (table.lookup(&user_op("**")), table.lookup(&user_op("++")))
        });
        assert_eq!(outer, (Fixity::DEFAULT, rightish()));
        assert!(current_fixities().is_empty());
    }

    #[test]
    fn parse_state_restored_after_panic() {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_parse_state(table_with("++"), true, || -> u8 { panic!("boom") })
        }));
        assert!(outcome.is_err());
        assert!(current_fixities().is_empty());
        assert_eq!(tolerate("e"), Err("e"));
    }

    #[test]
    fn tolerate_strict_returns_error() {
        assert_eq!(tolerate("bad"), Err("bad"));
        let result = with_parse_state(FixityTable::default(), false, || tolerate("bad"));
        assert_eq!(result, (Err("bad"), false));
    }

    #[test]
    fn tolerate_lenient_returns_placeholder_and_flags() {
        let result = with_parse_state(FixityTable::default(), true, || tolerate("bad"));
        assert_eq!(result, (Ok(Expr::Tuple(Vec::new())), true));
        let quiet = with_parse_state(FixityTable::default(), true, || 1);
        assert_eq!(quiet, (1, false));
    }

    #[test]
    fn extend_from_overwrites_and_adds() {
        let mut base = FixityTable::default();
        base.insert("++", Fixity::DEFAULT);
        let mut other = table_with("++");
        let nonassoc = Fixity {
            assoc: Assoc::NonAssoc,
            prec: 4,
        };
        other.insert("**", nonassoc);
        base.extend_from(&other);
        assert_eq!(base.lookup(&user_op("++")), rightish());
        assert_eq!(base.lookup(&user_op("**")), nonassoc);
        assert_eq!(base.entries().count(), 2);
    }

    #[test]
    fn is_empty_tracks_entries() {
        assert!(FixityTable::default().is_empty());
        assert!(!table_with("++").is_empty());
    }

    fn neg(inner: Expr) -> Expr {
        Expr::Neg(Box::new(inner))
    }

    fn negated(name: &str) -> Operand {
        Operand {
            negated: true,
            expr: leaf(name),
        }
    }

    #[test]
    fn negation_stops_at_binary_minus() {
        let chain = vec![(InfixOp::Builtin(BinOp::Sub), Operand::plain(leaf("b")))];
        let expected = builtin(BinOp::Sub, neg(leaf("a")), leaf("b"));
        let table = FixityTable::default();
        assert_eq!(resolve_signed(&table, negated("a"), chain), Ok(expected));
    }

    #[test]
    fn negation_absorbs_multiplication() {
        let chain = vec![(InfixOp::Builtin(BinOp::Mul), Operand::plain(leaf("b")))];
        let expected = neg(builtin(BinOp::Mul, leaf("a"), leaf("b")));
        let table = FixityTable::default();
        assert_eq!(resolve_signed(&table, negated("a"), chain), Ok(expected));
    }

    #[test]
    fn negation_absorbs_a_tighter_user_operator() {
        let mut table = FixityTable::default();
        table.insert(
            "^",
            Fixity {
                assoc: Assoc::Right,
                prec: 8,
            },
        );
        let chain = vec![(user_op("^"), Operand::plain(leaf("b")))];
        let expected = neg(user("^", leaf("a"), leaf("b")));
        assert_eq!(resolve_signed(&table, negated("a"), chain), Ok(expected));
    }

    #[test]
    fn negation_stops_before_a_looser_operator() {
        let chain = vec![
            (InfixOp::Builtin(BinOp::Mul), Operand::plain(leaf("b"))),
            (InfixOp::Builtin(BinOp::Add), Operand::plain(leaf("c"))),
        ];
        let product = builtin(BinOp::Mul, leaf("a"), leaf("b"));
        let expected = builtin(BinOp::Add, neg(product), leaf("c"));
        let table = FixityTable::default();
        assert_eq!(resolve_signed(&table, negated("a"), chain), Ok(expected));
    }

    #[test]
    fn negated_right_operand_stays_inside_the_tighter_operator() {
        let chain = vec![
            (InfixOp::Builtin(BinOp::Mul), negated("b")),
            (InfixOp::Builtin(BinOp::Add), Operand::plain(leaf("c"))),
        ];
        let product = builtin(BinOp::Mul, leaf("a"), neg(leaf("b")));
        let expected = builtin(BinOp::Add, product, leaf("c"));
        let table = FixityTable::default();
        let first = Operand::plain(leaf("a"));
        assert_eq!(resolve_signed(&table, first, chain), Ok(expected));
    }

    #[test]
    fn negation_conflicts_with_a_right_associative_level_six_operator() {
        let mut table = FixityTable::default();
        table.insert(
            "<>",
            Fixity {
                assoc: Assoc::Right,
                prec: 6,
            },
        );
        let chain = vec![(user_op("<>"), Operand::plain(leaf("b")))];
        let conflict = FixityError::AssociativityConflict {
            left: "-".to_string(),
            right: "<>".to_string(),
        };
        assert_eq!(resolve_signed(&table, negated("a"), chain), Err(conflict));
    }
}
