//! Runtime values, environments and errors for strict, call-by-value Core
//! evaluation, plus the [`eval`] entry point.
//!
//! [`eval`] runs a Core [`Term`] to a [`Value`] on the CEK machine in the
//! `machine` module (ADR 0008); it does not walk the tree itself. Branching
//! and arithmetic are encoded as reserved constructor names dispatched by the
//! machine (ADR 0001 Decision 3 Option A). Recursion uses
//! [`Value::RecClosure`] re-bound at every application (ADR 0001 Decision 4).
//! See `docs/CORE_OPERATIONAL_SEMANTICS.md`, `docs/adr/0001-arc-c-eval-model.md`
//! and `docs/adr/0008-core-cek-machine.md`.

#[cfg(test)]
use crate::term::Lit;
use crate::term::Term;
use std::fmt::{self, Display, Formatter};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Closure payloads — boxed to preempt clippy::large_enum_variant.
//
// These structs are `pub` so that the `pub Value` enum variants holding
// `Rc<ClosureData>` / `Rc<RecClosureData>` satisfy the `private_interfaces`
// lint. They are not re-exported from the crate root and remain effectively
// internal despite the `pub` visibility. The payloads are `Rc`-shared so that
// cloning a closure value (variable lookup, recursive re-binding) is a
// reference-count bump rather than a deep copy of the body.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ClosureData {
    pub(crate) param: String,
    pub(crate) param_ty: crate::ty::Type,
    pub(crate) body: Rc<Term>,
    pub(crate) env: Environment,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecClosureData {
    pub(crate) name: String,
    pub(crate) param: String,
    pub(crate) param_ty: crate::ty::Type,
    pub(crate) ann: crate::ty::Type,
    pub(crate) body: Rc<Term>,
    pub(crate) env: Environment,
}

// ---------------------------------------------------------------------------
// Value
// ---------------------------------------------------------------------------

/// A runtime value produced by the Core VM.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A 64-bit signed integer.
    Int(i64),
    /// A boolean.
    Bool(bool),
    /// The unit value.
    Unit,
    /// A Unicode scalar value (a code point), matching Haskell's `Char`.
    Char(char),
    /// A 64-bit float.
    Float(f64),
    /// A non-recursive closure (lambda + captured environment).
    Closure(std::rc::Rc<ClosureData>),
    /// A recursive closure produced by `letrec`; re-binds its own name at
    /// each application (ADR 0001 Decision 4).
    RecClosure(std::rc::Rc<RecClosureData>),
    /// A constructor value with evaluated arguments, shared behind an `Rc`
    /// in a [`Fields`] payload whose drop is iterative.
    Con(String, Fields),
}

impl Value {
    /// Builds a `Con` value named `name` whose `fields` are shared behind an `Rc`.
    pub fn con(name: impl Into<String>, fields: Vec<Value>) -> Self {
        Self::Con(name.into(), Fields(Rc::from(fields)))
    }
}

/// The shared field payload of a [`Value::Con`].
///
/// Dereferences to `[Value]`, so field access reads like a slice. Dropping
/// the last reference tears the fields down with an explicit worklist (see
/// `teardown`), so a long runtime-built constructor chain never recurses on
/// the native stack.
#[derive(Clone, PartialEq)]
pub struct Fields(Rc<[Value]>);

impl fmt::Debug for Fields {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

impl std::ops::Deref for Fields {
    type Target = [Value];

    fn deref(&self) -> &[Value] {
        &self.0
    }
}

impl Drop for Fields {
    fn drop(&mut self) {
        let Some(slots) = Rc::get_mut(&mut self.0) else {
            return;
        };
        let mut values = Vec::new();
        for slot in slots {
            take_heavy(slot, &mut values);
        }
        teardown(values, Vec::new());
    }
}

/// Whether dropping `value` can never recurse because it owns no payload.
fn is_leaf(value: &Value) -> bool {
    matches!(
        value,
        Value::Int(_) | Value::Bool(_) | Value::Unit | Value::Char(_) | Value::Float(_)
    )
}

/// Moves a non-leaf `slot` onto `values`, leaving `Value::Unit` behind.
fn take_heavy(slot: &mut Value, values: &mut Vec<Value>) {
    if !is_leaf(slot) {
        values.push(std::mem::replace(slot, Value::Unit));
    }
}

/// Moves the uniquely owned children of `value` onto the worklists, so the
/// later drop of `value` itself is shallow.
fn detach_value(value: &mut Value, values: &mut Vec<Value>, scopes: &mut Vec<Rc<Scope>>) {
    match value {
        Value::Con(_, fields) => {
            if let Some(slots) = Rc::get_mut(&mut fields.0) {
                for slot in slots {
                    take_heavy(slot, values);
                }
            }
        }
        Value::Closure(data) => {
            if let Some(owned) = Rc::get_mut(data) {
                scopes.extend(owned.env.head.take());
            }
        }
        Value::RecClosure(data) => {
            if let Some(owned) = Rc::get_mut(data) {
                scopes.extend(owned.env.head.take());
            }
        }
        Value::Int(_) | Value::Bool(_) | Value::Unit | Value::Char(_) | Value::Float(_) => {}
    }
}

/// Drops `values` and `scopes` with explicit worklists: every uniquely owned
/// payload is emptied before its owner drops, so no drop recurses deeper
/// than one shallow level. Shared payloads only lose one reference.
fn teardown(mut values: Vec<Value>, mut scopes: Vec<Rc<Scope>>) {
    loop {
        if let Some(scope) = scopes.pop() {
            if let Ok(Scope { value, parent, .. }) = Rc::try_unwrap(scope) {
                if !is_leaf(&value) {
                    values.push(value);
                }
                scopes.extend(parent);
            }
            continue;
        }
        let Some(mut value) = values.pop() else {
            return;
        };
        detach_value(&mut value, &mut values, &mut scopes);
    }
}

// ---------------------------------------------------------------------------
// Environment
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Scope {
    name: String,
    value: Value,
    parent: Option<std::rc::Rc<Scope>>,
}

/// A persistent environment mapping names to [`Value`]s, represented as an
/// `Rc` chain of [`Scope`] nodes so that [`extend`](Environment::extend) is
/// O(1) and shares structure with the parent (roadmap Amendment 1: no
/// whole-map clone).
#[derive(Debug, Clone, Default)]
pub struct Environment {
    head: Option<std::rc::Rc<Scope>>,
}

impl PartialEq for Environment {
    fn eq(&self, other: &Self) -> bool {
        self.visible_bindings() == other.visible_bindings()
    }
}

/// Drops a uniquely owned scope chain iteratively through `teardown`; a
/// shared chain only loses one reference, without allocating a worklist.
impl Drop for Environment {
    fn drop(&mut self) {
        let Some(head) = self.head.take() else {
            return;
        };
        if Rc::strong_count(&head) == 1 {
            teardown(Vec::new(), vec![head]);
        }
    }
}

impl Environment {
    /// Creates an empty environment.
    #[must_use]
    pub fn new() -> Self {
        Self { head: None }
    }

    /// Looks up `name` in the environment.
    #[must_use]
    pub fn lookup(&self, name: &str) -> Option<&Value> {
        let mut current = &self.head;
        while let Some(scope) = current {
            if scope.name == name {
                return Some(&scope.value);
            }
            current = &scope.parent;
        }
        None
    }

    /// Returns a new environment with `name` bound to `value`.
    #[must_use]
    pub fn extend(&self, name: &str, value: Value) -> Self {
        Self {
            head: Some(std::rc::Rc::new(Scope {
                name: name.to_string(),
                value,
                parent: self.head.clone(),
            })),
        }
    }

    fn visible_bindings(&self) -> std::collections::BTreeMap<&str, &Value> {
        let mut bindings = std::collections::BTreeMap::new();
        let mut current = &self.head;
        while let Some(scope) = current {
            bindings.entry(scope.name.as_str()).or_insert(&scope.value);
            current = &scope.parent;
        }
        bindings
    }
}

// ---------------------------------------------------------------------------
// EvalError
// ---------------------------------------------------------------------------

/// A runtime evaluation error.
#[derive(Debug, Clone, PartialEq)]
pub enum EvalError {
    /// A variable was not found in the environment.
    UnboundVar(String),
    /// A non-function value was applied as a function.
    NotAFunction,
    /// A value of an unexpected type was encountered by a primitive.
    TypeMismatch {
        /// The expected type or shape.
        expected: String,
        /// The actual type tag found.
        found: String,
    },
    /// Division by zero (`Int`, or `Float` by `0.0` / `-0.0`).
    DivisionByZero,
    /// A checked integer arithmetic operation overflowed.
    ArithmeticOverflow,
    /// An operand to `eq` was not a comparable base value.
    NotComparable(String),
    /// A `Case` scrutinee's constructor matched no alternative.
    NoMatchingAlt(String),
    /// The machine exhausted its configured transition limit.
    StepLimit,
}

impl Display for EvalError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnboundVar(n) => write!(f, "unbound variable: {n}"),
            Self::NotAFunction => write!(f, "applied a non-function value"),
            Self::TypeMismatch { expected, found } => {
                write!(f, "type mismatch: expected {expected}, found {found}")
            }
            Self::DivisionByZero => write!(f, "division by zero"),
            Self::ArithmeticOverflow => write!(f, "integer arithmetic overflow"),
            Self::NotComparable(kind) => {
                write!(f, "eq: {kind} values are not comparable")
            }
            Self::NoMatchingAlt(con) => {
                write!(f, "no matching alternative for constructor {con}")
            }
            Self::StepLimit => write!(f, "step limit exceeded"),
        }
    }
}

impl std::error::Error for EvalError {}

/// Shorthand result type for evaluation.
pub type EvalResult = Result<Value, EvalError>;

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Evaluates `term` under `env`, returning a [`Value`] or an [`EvalError`].
///
/// # Errors
/// Returns [`EvalError`] on unbound variables, type mismatches, division by
/// zero, arithmetic overflow, or application of a non-function. Runs
/// unbounded, replacing native-stack recursion.
pub fn eval(term: &Term, env: &Environment) -> EvalResult {
    eval_with_fuel(term, env, None)
}

/// Evaluates `term` under `env` like [`eval`], performing at most `fuel`
/// machine transitions when `fuel` is `Some`; `None` runs unbounded.
///
/// # Errors
/// The errors of [`eval`], plus [`EvalError::StepLimit`] when `fuel` is
/// exhausted before a value is reached.
pub fn eval_with_fuel(term: &Term, env: &Environment, fuel: Option<usize>) -> EvalResult {
    crate::machine::run(term, env, fuel)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base_type::BaseType;
    use crate::builder::{
        app, base_ty, bool_, char_, con, fun_ty, int, lam, let_, letrec, unit, var,
    };

    fn env() -> Environment {
        Environment::new()
    }

    #[test]
    fn eval_with_fuel_honours_the_budget() {
        assert_eq!(eval_with_fuel(&int(42), &env(), None), Ok(Value::Int(42)));
        assert_eq!(
            eval_with_fuel(&int(42), &env(), Some(100)),
            Ok(Value::Int(42))
        );
        let starved = eval_with_fuel(&int(42), &env(), Some(0));
        assert!(matches!(starved, Err(EvalError::StepLimit)), "{starved:?}");
    }

    #[test]
    fn literal_int() {
        assert_eq!(eval(&int(42), &env()), Ok(Value::Int(42)));
    }

    #[test]
    fn literal_bool() {
        assert_eq!(eval(&bool_(true), &env()), Ok(Value::Bool(true)));
    }

    #[test]
    fn literal_unit() {
        assert_eq!(eval(&unit(), &env()), Ok(Value::Unit));
    }

    #[test]
    fn identity_application() -> Result<(), crate::error::BuildError> {
        let id = lam("x", BaseType::Int, var("x")?)?;
        let t = app(id, int(5));
        assert_eq!(eval(&t, &env()), Ok(Value::Int(5)));
        Ok(())
    }

    #[test]
    fn let_binding() -> Result<(), crate::error::BuildError> {
        let t = let_("x", int(7), var("x")?)?;
        assert_eq!(eval(&t, &env()), Ok(Value::Int(7)));
        Ok(())
    }

    #[test]
    fn if_true_branch() -> Result<(), crate::error::BuildError> {
        let t = con("if", vec![bool_(true), int(1), int(2)])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Int(1)));
        Ok(())
    }

    #[test]
    fn if_false_branch() -> Result<(), crate::error::BuildError> {
        let t = con("if", vec![bool_(false), int(1), int(2)])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Int(2)));
        Ok(())
    }

    #[test]
    fn if_lazy_untaken_branch() -> Result<(), crate::error::BuildError> {
        // The else branch references an unbound variable — eval must NOT touch it.
        let t = con("if", vec![bool_(true), int(42), var("nope")?])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Int(42)));
        Ok(())
    }

    #[test]
    fn arith_add() -> Result<(), crate::error::BuildError> {
        let t = con("+", vec![int(3), int(4)])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Int(7)));
        Ok(())
    }

    #[test]
    fn arith_sub() -> Result<(), crate::error::BuildError> {
        let t = con("-", vec![int(10), int(4)])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Int(6)));
        Ok(())
    }

    #[test]
    fn arith_mul() -> Result<(), crate::error::BuildError> {
        let t = con("*", vec![int(3), int(7)])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Int(21)));
        Ok(())
    }

    #[test]
    fn arith_div() -> Result<(), crate::error::BuildError> {
        let t = con("/", vec![int(10), int(2)])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Int(5)));
        Ok(())
    }

    #[test]
    fn division_by_zero() -> Result<(), crate::error::BuildError> {
        let t = con("/", vec![int(1), int(0)])?;
        assert_eq!(eval(&t, &env()), Err(EvalError::DivisionByZero));
        Ok(())
    }

    #[test]
    fn arithmetic_overflow() -> Result<(), crate::error::BuildError> {
        let t = con("+", vec![int(i64::MAX), int(1)])?;
        assert_eq!(eval(&t, &env()), Err(EvalError::ArithmeticOverflow));
        Ok(())
    }

    #[test]
    fn cmp_less_than_true() -> Result<(), crate::error::BuildError> {
        let t = con("<", vec![int(1), int(2)])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Bool(true)));
        Ok(())
    }

    #[test]
    fn cmp_less_than_false() -> Result<(), crate::error::BuildError> {
        let t = con("<", vec![int(5), int(2)])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Bool(false)));
        Ok(())
    }

    #[test]
    fn cmp_non_int_type_mismatch() -> Result<(), crate::error::BuildError> {
        let t = con("<", vec![bool_(true), int(1)])?;
        assert!(matches!(
            eval(&t, &env()),
            Err(EvalError::TypeMismatch { .. })
        ));
        Ok(())
    }

    #[test]
    fn eq_equal_ints() -> Result<(), crate::error::BuildError> {
        let t = con("eq", vec![int(3), int(3)])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Bool(true)));
        Ok(())
    }

    #[test]
    fn eq_unequal_ints() -> Result<(), crate::error::BuildError> {
        let t = con("eq", vec![int(3), int(4)])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Bool(false)));
        Ok(())
    }

    #[test]
    fn eq_float_nan_reflexive() {
        // NaN == NaN via to_bits is intentionally true (ADR 0001).
        let term = Term::Con(
            "eq".to_string(),
            vec![],
            Rc::from([
                Term::Lit(Lit::Float(f64::NAN)),
                Term::Lit(Lit::Float(f64::NAN)),
            ]),
        );
        assert_eq!(eval(&term, &Environment::new()), Ok(Value::Bool(true)));
    }

    #[test]
    fn eq_closure_not_comparable() -> Result<(), crate::error::BuildError> {
        let cl = lam("x", BaseType::Int, var("x")?)?;
        let t = con("eq", vec![cl, int(1)])?;
        assert!(matches!(eval(&t, &env()), Err(EvalError::NotComparable(_))));
        Ok(())
    }

    #[test]
    fn literal_char() {
        assert_eq!(eval(&char_('a'), &env()), Ok(Value::Char('a')));
    }

    #[test]
    fn char_eq_true() -> Result<(), crate::error::BuildError> {
        let t = con("eq", vec![char_('a'), char_('a')])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Bool(true)));
        Ok(())
    }

    #[test]
    fn char_cmp_less_than() -> Result<(), crate::error::BuildError> {
        let t = con("<", vec![char_('a'), char_('b')])?;
        assert_eq!(eval(&t, &env()), Ok(Value::Bool(true)));
        Ok(())
    }

    #[test]
    fn eq_mismatched_base_is_type_error() -> Result<(), crate::error::BuildError> {
        // Lint-clean Core never compares mismatched base types (slice 6e), so
        // eval rejects them as a hard type error instead of returning false.
        let t = con("eq", vec![int(1), bool_(true)])?;
        assert!(matches!(
            eval(&t, &env()),
            Err(EvalError::TypeMismatch { .. })
        ));
        Ok(())
    }

    #[test]
    fn non_reserved_con() -> Result<(), crate::error::BuildError> {
        let t = con("Pair", vec![int(1), bool_(true)])?;
        assert_eq!(
            eval(&t, &env()),
            Ok(Value::con(
                "Pair".to_string(),
                vec![Value::Int(1), Value::Bool(true)]
            ))
        );
        Ok(())
    }

    #[test]
    fn strlen_is_ordinary_con() -> Result<(), crate::error::BuildError> {
        // After slice 6a this name is no longer reserved: a Con with that
        // name is an ordinary constructor value.
        let t = con("strlen", vec![char_('a')])?;
        assert_eq!(
            eval(&t, &env()),
            Ok(Value::con("strlen".to_string(), vec![Value::Char('a')]))
        );
        Ok(())
    }

    #[test]
    fn strcat_is_ordinary_con() -> Result<(), crate::error::BuildError> {
        // After slice 6a this name is no longer reserved: a Con with that
        // name is an ordinary constructor value.
        let t = con("strcat", vec![char_('a'), char_('b')])?;
        assert_eq!(
            eval(&t, &env()),
            Ok(Value::con(
                "strcat".to_string(),
                vec![Value::Char('a'), Value::Char('b')]
            ))
        );
        Ok(())
    }

    #[test]
    fn unbound_variable() {
        let t = crate::term::Term::Var("x".to_string());
        assert_eq!(
            eval(&t, &env()),
            Err(EvalError::UnboundVar("x".to_string()))
        );
    }

    #[test]
    fn not_a_function() {
        let t = app(int(1), int(2));
        assert_eq!(eval(&t, &env()), Err(EvalError::NotAFunction));
    }

    /// Belt-and-suspenders guard: requires >=2 levels of recursion unrolling.
    /// A plain-Closure one-shot self-bind would fail here with UnboundVar("fac").
    #[test]
    fn recursion_depth_two_or_more() -> Result<(), crate::error::BuildError> {
        // letrec fac = \n:int. if (eq n 0) 1 (* n (fac (- n 1))) in fac 3
        let body = con(
            "if",
            vec![
                con("eq", vec![var("n")?, int(0)])?,
                int(1),
                con(
                    "*",
                    vec![
                        var("n")?,
                        app(var("fac")?, con("-", vec![var("n")?, int(1)])?),
                    ],
                )?,
            ],
        )?;
        let fac_lam = lam("n", BaseType::Int, body)?;
        let fac_ty = fun_ty(base_ty(BaseType::Int), base_ty(BaseType::Int));
        let t = letrec("fac", fac_ty, fac_lam, app(var("fac")?, int(3)))?;
        assert_eq!(eval(&t, &env()), Ok(Value::Int(6)));
        Ok(())
    }

    #[test]
    fn tylam_tyapp_are_erased() -> Result<(), crate::error::BuildError> {
        use crate::builder::{tvar, tyapp, tylam};
        // /\\a. \\x: a. x  instantiated at Int applied to 5, and at Bool to true.
        let poly = tylam("a", lam("x", tvar("a")?, var("x")?)?)?;
        let at_int = app(tyapp(poly.clone(), base_ty(BaseType::Int)), int(5));
        assert_eq!(eval(&at_int, &env()), Ok(Value::Int(5)));
        let at_bool = app(tyapp(poly, base_ty(BaseType::Bool)), bool_(true));
        assert_eq!(eval(&at_bool, &env()), Ok(Value::Bool(true)));
        Ok(())
    }

    #[test]
    fn typed_con_evaluates_and_ignores_ty_args() -> Result<(), crate::error::BuildError> {
        use crate::builder::con_at;
        let t = con_at("Just", vec![base_ty(BaseType::Int)], vec![int(7)])?;
        assert_eq!(
            eval(&t, &env()),
            Ok(Value::con("Just".to_string(), vec![Value::Int(7)]))
        );
        Ok(())
    }

    #[test]
    fn fields_debug_renders_like_a_slice() {
        let value = Value::con("Pair", vec![Value::Int(1)]);
        assert_eq!(format!("{value:?}"), "Con(\"Pair\", [Int(1)])");
    }

    /// Environments compare by their visible bindings: a shadowed binding
    /// does not count.
    #[test]
    fn environments_compare_by_visible_bindings() {
        let shadowed = Environment::new()
            .extend("x", Value::Int(1))
            .extend("x", Value::Int(2));
        let direct = Environment::new().extend("x", Value::Int(2));
        let stale = Environment::new().extend("x", Value::Int(1));
        assert_eq!(shadowed, direct);
        assert_ne!(shadowed, stale);
    }

    #[test]
    fn eval_errors_display_their_messages() {
        let errors = [
            EvalError::UnboundVar("x".to_string()),
            EvalError::NotAFunction,
            EvalError::TypeMismatch {
                expected: "int".to_string(),
                found: "bool".to_string(),
            },
            EvalError::DivisionByZero,
            EvalError::ArithmeticOverflow,
            EvalError::NotComparable("closure".to_string()),
            EvalError::NoMatchingAlt("Nil".to_string()),
            EvalError::StepLimit,
        ];
        let expected = [
            "unbound variable: x",
            "applied a non-function value",
            "type mismatch: expected int, found bool",
            "division by zero",
            "integer arithmetic overflow",
            "eq: closure values are not comparable",
            "no matching alternative for constructor Nil",
            "step limit exceeded",
        ];
        let texts: Vec<String> = errors.iter().map(ToString::to_string).collect();
        assert_eq!(texts, expected);
    }
}
