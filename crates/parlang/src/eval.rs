/// Evaluator/Interpreter for the `ParLang` language
/// This module implements the runtime evaluation of `ParLang` expressions
use crate::ast::{BinOp, Decl, Expr, Literal, Pattern, Program};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

/// Stack reserved for evaluation workers.
///
/// At the policy limit, 4,000 × 30,608 B is about 117 MiB, leaving roughly 2.19× capacity in a
/// 256 MiB worker stack. The 30,608 B/increment figure was recorded on 2026-08-20; it is not
/// asserted anywhere. Its measurement procedure is reproduced (the value is printed rather than
/// pinned) by the test `measures_stack_bytes_per_eval_depth_increment_in_test_profile`, which
/// runs under a smaller 4 MiB test-profile stack and a depth limit of 128, not the 256 MiB
/// production worker.
pub const EVALUATOR_STACK_SIZE: usize = 256 * 1024 * 1024;

/// Failure while starting or joining an evaluator worker.
#[derive(Debug)]
pub enum EvaluatorStackError {
    /// The operating system could not create the evaluator worker.
    Spawn(std::io::Error),
    /// The evaluator worker panicked, optionally with its recovered message.
    WorkerPanicked(Option<String>),
}

impl fmt::Display for EvaluatorStackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EvaluatorStackError::Spawn(error) => {
                write!(f, "failed to spawn evaluator worker: {error}")
            }
            EvaluatorStackError::WorkerPanicked(Some(message)) => {
                write!(f, "evaluator worker panicked: {message}")
            }
            EvaluatorStackError::WorkerPanicked(None) => write!(f, "evaluator worker panicked"),
        }
    }
}

impl std::error::Error for EvaluatorStackError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EvaluatorStackError::Spawn(error) => Some(error),
            EvaluatorStackError::WorkerPanicked(_) => None,
        }
    }
}

/// Runs a `Send` result-producing operation on a dedicated evaluator stack.
///
/// `Value` and `Environment` are not `Send`, so callers must turn results into a `Send` payload
/// such as formatted text before the worker returns.
///
/// # Errors
///
/// Returns an error when the evaluator worker cannot be spawned or panics.
pub fn run_on_evaluator_stack<F, R>(f: F) -> Result<R, EvaluatorStackError>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let worker = std::thread::Builder::new()
        .stack_size(EVALUATOR_STACK_SIZE)
        .spawn(f)
        .map_err(EvaluatorStackError::Spawn)?;

    worker.join().map_err(|payload| {
        let message = payload
            .downcast_ref::<&'static str>()
            .map(ToString::to_string)
            .or_else(|| payload.downcast_ref::<String>().cloned());
        EvaluatorStackError::WorkerPanicked(message)
    })
}

/// Policy limit for non-tail evaluator recursion.
///
/// A depth of 4,000 commits about 117 MiB at the 30,608 B per increment recorded on 2026-08-20;
/// the 256 MiB evaluator worker stack therefore provides roughly 2.19× capacity. That figure is
/// not asserted; its measurement procedure is reproduced by
/// `measures_stack_bytes_per_eval_depth_increment_in_test_profile`. Curried multi-argument
/// tail loops remain flat across their ramps, as verified by
/// `curried_if_tail_rec_stays_flat_across_ramp`,
/// `curried_match_tail_rec_stays_flat_across_ramp`, and
/// `saturated_partial_curried_rec_stays_flat_across_ramp`.
///
/// Historical measurement (2026-08, superseded): a lower aggregate cost was observed before the
/// current measurement. A one-increment trace was inferred as
/// `eval_with_tco@d → eval_inner(BinOp@d) → eval_inner(App@d+1) → eval_app@d+1 →
/// eval_with_tco@d+1`, with an 83.0% (20,656 B) `eval_with_tco→eval_app` split and 17.0%
/// (4,240 B) return path. This gave an arm-extraction ceiling of about 83%, below the 91.6%
/// required reduction. The split and ceiling are no longer re-derivable because the known-wrong
/// per-frame diagnostic was removed; re-derivation requires new instrumentation. The aggregate
/// cost remains reproducible with `measures_stack_bytes_per_eval_depth_increment_in_test_profile`.
const DEFAULT_MAX_EVAL_DEPTH: usize = 4_000;

#[cfg(test)]
thread_local! {
    static MAX_EVAL_DEPTH: Cell<usize> = const { Cell::new(0) };
    static EVAL_DEPTH_LIMIT_OVERRIDE: Cell<Option<usize>> = const { Cell::new(None) };
    static STACK_POINTER_MEASUREMENT_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static ENTRY_STACK_POINTER: Cell<Option<usize>> = const { Cell::new(None) };
    static DEEPEST_STACK_POINTER: Cell<Option<usize>> = const { Cell::new(None) };
    static COUNT_EVAL_INNER: Cell<usize> = const { Cell::new(0) };
    static COUNT_EVAL_APP: Cell<usize> = const { Cell::new(0) };
    static COUNT_EVAL_WITH_TCO: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn take_max_eval_depth() -> usize {
    MAX_EVAL_DEPTH.with(|max_depth| max_depth.replace(0))
}

/// Overrides the evaluation-depth limit only so tests can trip the guard without exhausting the
/// native stack.
#[cfg(test)]
fn set_eval_depth_limit_override(limit: Option<usize>) {
    EVAL_DEPTH_LIMIT_OVERRIDE.with(|override_limit| override_limit.set(limit));
}

#[cfg(test)]
fn clear_eval_depth_limit_override() {
    set_eval_depth_limit_override(None);
}

#[cfg(test)]
fn start_stack_pointer_measurement() {
    STACK_POINTER_MEASUREMENT_ACTIVE.with(|active| active.set(true));
    ENTRY_STACK_POINTER.with(|entry| entry.set(None));
    DEEPEST_STACK_POINTER.with(|deepest| deepest.set(None));
}

#[cfg(test)]
fn take_stack_pointer_measurement() -> Option<(usize, usize)> {
    STACK_POINTER_MEASUREMENT_ACTIVE.with(|active| active.set(false));
    let entry = ENTRY_STACK_POINTER.with(|entry| entry.replace(None));
    let deepest = DEEPEST_STACK_POINTER.with(|deepest| deepest.replace(None));
    entry.zip(deepest)
}

#[cfg(test)]
fn reset_frame_diagnostics() {
    COUNT_EVAL_INNER.with(|count| count.set(0));
    COUNT_EVAL_APP.with(|count| count.set(0));
    COUNT_EVAL_WITH_TCO.with(|count| count.set(0));
}

#[cfg(test)]
fn frame_diagnostic_entry_counts() -> (usize, usize, usize) {
    COUNT_EVAL_INNER.with(|eval_inner| {
        COUNT_EVAL_APP.with(|eval_app| {
            COUNT_EVAL_WITH_TCO
                .with(|eval_with_tco| (eval_inner.get(), eval_app.get(), eval_with_tco.get()))
        })
    })
}

/// Runtime values in the language
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Bool(bool),
    Char(char),
    Float(f64),
    /// Closure: parameter name, shared body, captured environment
    Closure(String, Rc<Expr>, Environment),
    /// Recursive closure: function name, parameter name, body, environment
    RecClosure(String, String, Rc<Expr>, Environment),
    /// Closure sharing a function body with the closure it was peeled from:
    /// parameter name, shared root body, number of `Expr::Fun` layers to
    /// descend from the root to reach this closure's body, and captured
    /// environment. `Closure(p, body, env)` behaves like
    /// `PeeledClosure(p, body, 0, env)`.
    /// The derived `PartialEq` compares the root body and layer count, so a
    /// `PeeledClosure` never equals a `Closure` with the same meaning.
    PeeledClosure(String, Rc<Expr>, usize, Environment),
    /// Tuple of values
    Tuple(Fields),
    /// Record value: field name -> value
    /// Uses `HashMap` for O(1) field access at runtime
    Record(RecordFields),
    /// Variant value (sum type instance)
    /// Variant: (`constructor_name`, `payload_values`)
    /// e.g., Some(42) -> Variant("Some", vec![Int(42)])
    ///       None -> Variant("None", vec![])
    ///       Cons(1, rest) -> Variant("Cons", vec![Int(1), <list>])
    Variant(String, Fields),
}

impl Value {
    /// Builds a `Variant` value named `name` whose `fields` are shared behind an `Rc`.
    pub fn variant(name: impl Into<String>, fields: Vec<Value>) -> Self {
        Self::Variant(name.into(), Fields(Rc::from(fields)))
    }

    /// Builds a `Tuple` value whose `values` are shared behind an `Rc`.
    pub fn tuple(values: Vec<Value>) -> Self {
        Self::Tuple(Fields(Rc::from(values)))
    }

    /// Builds a `Record` value from `fields`, sharing the field map behind an `Rc`.
    pub fn record(fields: impl IntoIterator<Item = (String, Value)>) -> Self {
        Self::Record(RecordFields(Rc::new(fields.into_iter().collect())))
    }
}

/// The shared payload of a [`Value::Tuple`] or [`Value::Variant`].
///
/// Dereferences to `[Value]`. Dropping the last reference tears the payload
/// down with an explicit worklist (see `teardown`), so a long runtime-built
/// list never recurses on the native stack.
#[derive(Clone, PartialEq)]
pub struct Fields(Rc<[Value]>);

impl fmt::Debug for Fields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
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

/// The shared field map of a [`Value::Record`].
///
/// Dereferences to `HashMap<String, Value>` and drops iteratively like
/// [`Fields`].
#[derive(Clone, PartialEq)]
pub struct RecordFields(Rc<HashMap<String, Value>>);

impl fmt::Debug for RecordFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

impl std::ops::Deref for RecordFields {
    type Target = HashMap<String, Value>;

    fn deref(&self) -> &HashMap<String, Value> {
        &self.0
    }
}

impl Drop for RecordFields {
    fn drop(&mut self) {
        let Some(map) = Rc::get_mut(&mut self.0) else {
            return;
        };
        let values: Vec<Value> = map
            .drain()
            .map(|(_, field)| field)
            .filter(|field| !is_leaf(field))
            .collect();
        teardown(values, Vec::new());
    }
}

/// Whether dropping `value` can never recurse because it owns no payload.
fn is_leaf(value: &Value) -> bool {
    matches!(
        value,
        Value::Int(_) | Value::Bool(_) | Value::Char(_) | Value::Float(_)
    )
}

/// Moves a non-leaf `slot` onto `values`, leaving `Value::Int(0)` behind.
fn take_heavy(slot: &mut Value, values: &mut Vec<Value>) {
    if !is_leaf(slot) {
        values.push(std::mem::replace(slot, Value::Int(0)));
    }
}

/// Empties the uniquely owned frame of `env` onto the worklists: its
/// bindings go to `values`, its `parent` and `fallback` to `envs`.
fn detach_frame(env: &mut Environment, values: &mut Vec<Value>, envs: &mut Vec<Environment>) {
    let Some(frame) = Rc::get_mut(&mut env.frame) else {
        return;
    };
    values.extend(
        frame
            .bindings
            .drain()
            .map(|(_, value)| value)
            .filter(|value| !is_leaf(value)),
    );
    envs.extend(frame.parent.take());
    envs.extend(frame.fallback.take());
}

/// Moves the uniquely owned children of `value` onto the worklists, so the
/// later drop of `value` itself is shallow.
fn detach_value(value: &mut Value, values: &mut Vec<Value>, envs: &mut Vec<Environment>) {
    match value {
        Value::Tuple(fields) | Value::Variant(_, fields) => {
            if let Some(slots) = Rc::get_mut(&mut fields.0) {
                for slot in slots {
                    take_heavy(slot, values);
                }
            }
        }
        Value::Record(fields) => {
            if let Some(map) = Rc::get_mut(&mut fields.0) {
                values.extend(
                    map.drain()
                        .map(|(_, field)| field)
                        .filter(|field| !is_leaf(field)),
                );
            }
        }
        Value::Closure(_, _, env)
        | Value::RecClosure(_, _, _, env)
        | Value::PeeledClosure(_, _, _, env) => {
            detach_frame(env, values, envs);
        }
        Value::Int(_) | Value::Bool(_) | Value::Char(_) | Value::Float(_) => {}
    }
}

/// Drops `values` and `envs` with explicit worklists: every uniquely owned
/// payload or frame is emptied before its owner drops, so no drop recurses
/// deeper than one shallow level. Shared payloads only lose one reference.
fn teardown(mut values: Vec<Value>, mut envs: Vec<Environment>) {
    loop {
        if let Some(mut env) = envs.pop() {
            detach_frame(&mut env, &mut values, &mut envs);
            continue;
        }
        let Some(mut value) = values.pop() else {
            return;
        };
        detach_value(&mut value, &mut values, &mut envs);
    }
}

/// Drops a uniquely owned frame chain iteratively through `teardown`; a
/// shared frame only loses one reference.
impl Drop for Environment {
    fn drop(&mut self) {
        let mut values = Vec::new();
        let mut envs = Vec::new();
        detach_frame(self, &mut values, &mut envs);
        teardown(values, envs);
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Value::Int(n) => write!(f, "{n}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Float(fl) => write!(f, "{fl}"),
            Value::Char(c) => {
                write!(f, "'")?;
                match c {
                    '\n' => write!(f, "\\n")?,
                    '\t' => write!(f, "\\t")?,
                    '\r' => write!(f, "\\r")?,
                    '\\' => write!(f, "\\\\")?,
                    '\'' => write!(f, "\\'")?,
                    _ => write!(f, "{c}")?,
                }
                write!(f, "'")
            }
            Value::Closure(param, _, _) | Value::PeeledClosure(param, _, _, _) => {
                write!(f, "<function {param}>")
            }
            Value::RecClosure(name, _, _, _) => write!(f, "<recursive function {name}>"),
            Value::Tuple(values) => {
                write!(f, "(")?;
                for (i, val) in values.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{val}")?;
                }
                write!(f, ")")
            }
            Value::Record(fields) => {
                write!(f, "{{")?;
                // Sort fields by name for consistent display
                let mut sorted_fields: Vec<_> = fields.iter().collect();
                sorted_fields.sort_by_key(|(name, _)| *name);

                for (i, (name, value)) in sorted_fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{name}: {value}")?;
                }
                write!(f, "}}")
            }
            Value::Variant(ctor, args) => {
                write!(f, "{ctor}")?;
                if !args.is_empty() {
                    write!(f, "(")?;
                    for (i, arg) in args.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{arg}")?;
                    }
                    write!(f, ")")?;
                }
                Ok(())
            }
        }
    }
}

/// Constructor information for sum types
#[derive(Debug, Clone, PartialEq)]
pub struct ConstructorInfo {
    /// Type name this constructor belongs to
    pub type_name: String,
    /// Number of arguments this constructor takes
    pub arity: usize,
}

/// Environment for variable bindings.
///
/// Every frame lives behind an `Rc`, so cloning, `extend` and `merge` are
/// O(1) and never copy a binding map; `bind` and `register_constructor` copy
/// the nearest frame on write only when it is shared, leaving ancestors
/// frozen. A merged
/// environment additionally retains a fallback parent so both source chains
/// remain shared. The recursion knot rebinds itself at call time, so frames
/// only point to ancestors and cannot form an `Rc` cycle. Consequently,
/// environments with identical reachable bindings but different frame shapes
/// compare unequal. This also affects closure equality through `Value`; it has
/// no current observable effect because value equality and literal pattern
/// matching only compare scalar values. A future equality-on-values builtin
/// must account for it explicitly.
#[derive(Debug, Clone, PartialEq)]
pub struct Environment {
    frame: Rc<Frame>,
}

/// One environment frame: its own bindings and constructors plus the shared
/// `parent` and `fallback` environments.
#[derive(Debug, Clone, PartialEq)]
struct Frame {
    bindings: HashMap<String, Value>,
    constructors: HashMap<String, ConstructorInfo>,
    parent: Option<Environment>,
    fallback: Option<Environment>,
}

impl Environment {
    /// Wraps `frame` in a fresh `Rc`.
    fn from_frame(frame: Frame) -> Self {
        Environment {
            frame: Rc::new(frame),
        }
    }

    #[must_use]
    pub fn new() -> Self {
        Self::from_frame(Frame {
            bindings: HashMap::new(),
            constructors: HashMap::new(),
            parent: None,
            fallback: None,
        })
    }

    pub fn bind(&mut self, name: String, value: Value) {
        Rc::make_mut(&mut self.frame).bindings.insert(name, value);
    }

    pub fn lookup(&self, name: &str) -> Option<&Value> {
        self.frame.bindings.get(name).or_else(|| {
            self.frame
                .parent
                .as_ref()
                .and_then(|parent| parent.lookup(name))
                .or_else(|| {
                    self.frame
                        .fallback
                        .as_ref()
                        .and_then(|fallback| fallback.lookup(name))
                })
        })
    }

    #[must_use]
    pub fn extend(&self, name: String, value: Value) -> Self {
        let mut bindings = HashMap::new();
        bindings.insert(name, value);
        Self::from_frame(Frame {
            bindings,
            constructors: HashMap::new(),
            parent: Some(self.clone()),
            fallback: None,
        })
    }

    #[must_use]
    pub fn merge(&self, other: &Environment) -> Self {
        Self::from_frame(Frame {
            bindings: HashMap::new(),
            constructors: HashMap::new(),
            parent: Some(other.clone()),
            fallback: Some(self.clone()),
        })
    }

    pub fn register_constructor(&mut self, name: String, info: ConstructorInfo) {
        Rc::make_mut(&mut self.frame)
            .constructors
            .insert(name, info);
    }

    pub fn lookup_constructor(&self, name: &str) -> Option<&ConstructorInfo> {
        self.frame.constructors.get(name).or_else(|| {
            self.frame
                .parent
                .as_ref()
                .and_then(|parent| parent.lookup_constructor(name))
                .or_else(|| {
                    self.frame
                        .fallback
                        .as_ref()
                        .and_then(|fallback| fallback.lookup_constructor(name))
                })
        })
    }

    /// Get constructor information by name (used by exhaustiveness checker)
    pub fn get_constructor(&self, name: &str) -> Option<&ConstructorInfo> {
        self.lookup_constructor(name)
    }

    /// Get all constructors for a given type name (used by exhaustiveness checker)
    pub fn get_constructors_for_type(&self, type_name: &str) -> Vec<String> {
        let mut constructors = Vec::new();
        let mut seen = HashSet::new();
        self.collect_constructors_for_type(type_name, &mut seen, &mut constructors);
        constructors
    }

    fn collect_constructors_for_type(
        &self,
        type_name: &str,
        seen: &mut HashSet<String>,
        constructors: &mut Vec<String>,
    ) {
        for (name, info) in &self.frame.constructors {
            if !seen.insert(name.clone()) {
                continue;
            }
            if info.type_name == type_name {
                constructors.push(name.clone());
            }
        }
        if let Some(parent) = &self.frame.parent {
            parent.collect_constructors_for_type(type_name, seen, constructors);
        }
        if let Some(fallback) = &self.frame.fallback {
            fallback.collect_constructors_for_type(type_name, seen, constructors);
        }
    }
}

impl Default for Environment {
    fn default() -> Self {
        Self::new()
    }
}

/// Evaluation errors
#[derive(Debug, Clone, PartialEq)]
pub enum EvalError {
    UnboundVariable(String),
    TypeError(String),
    DivisionByZero,
    /// An `import` declaration reached the evaluator; imports are linked by
    /// the module loader before evaluation. The payload is the full message.
    UnresolvedImport(String),
    IndexOutOfBounds(String),
    /// Field not found in record: field name, available fields
    FieldNotFound(String, Vec<String>),
    /// Expected record but got a different type
    RecordExpected(String),
    /// Unknown constructor
    UnknownConstructor(String),
    /// Constructor arity mismatch: name, expected, got
    ConstructorArityMismatch(String, usize, usize),
    /// Pattern match is non-exhaustive
    PatternMatchNonExhaustive,
    /// Evaluation exceeded the non-tail recursion policy limit.
    RecursionLimit,
    /// Evaluation exhausted the opt-in step budget (`--fuel`).
    StepLimit,
    /// A `class`/`instance` declaration reached the evaluator untranslated,
    /// i.e. a program evaluated without type checking and dictionary
    /// insertion. The payload names it, e.g. `class Eq`. Front ends run the
    /// erased dictionary translation instead (ADR 0013).
    ClassesNotExecutable(String),
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            EvalError::UnboundVariable(name) => write!(f, "Unbound variable: {name}"),
            EvalError::TypeError(msg) => write!(f, "Type error: {msg}"),
            EvalError::DivisionByZero => write!(f, "Division by zero"),
            EvalError::UnresolvedImport(msg) => write!(f, "{msg}"),
            EvalError::IndexOutOfBounds(msg) => write!(f, "Index out of bounds: {msg}"),
            EvalError::FieldNotFound(field, available) => {
                write!(
                    f,
                    "Field '{field}' not found. Available fields: {available:?}"
                )
            }
            EvalError::RecordExpected(got) => {
                write!(f, "Expected record, got {got}")
            }
            EvalError::UnknownConstructor(name) => {
                write!(f, "Unknown constructor: {name}")
            }
            EvalError::ConstructorArityMismatch(name, expected, got) => {
                write!(
                    f,
                    "Constructor {name} expects {expected} arguments, got {got}"
                )
            }
            EvalError::PatternMatchNonExhaustive => {
                write!(f, "Pattern match is non-exhaustive")
            }
            EvalError::RecursionLimit => write!(f, "recursion limit exceeded"),
            EvalError::StepLimit => write!(f, "step limit exceeded"),
            EvalError::ClassesNotExecutable(what) => {
                write!(f, "type classes are not executable yet: {what}")
            }
        }
    }
}

impl std::error::Error for EvalError {}

/// Evaluate a recursive function body with tail call optimization (TCO)
///
/// This function implements tail call optimization for recursive functions. Instead of
/// creating a new stack frame for each recursive call, it iteratively updates the
/// environment and re-evaluates the body expression. This allows deep recursion without
/// stack overflow for tail-recursive functions.
///
/// # Arguments
/// * `body` - The body expression of the recursive function
/// * `initial_env` - The initial environment with the argument bindings
/// * `rec_name` - The name of the recursive function
/// * `param_names` - The names of the saturated function parameters
/// * `closure_env` - The environment captured in the closure
///
/// # Returns
/// The result value of evaluating the function, or an error
///
/// # Example
/// For a tail-recursive factorial with accumulator:
/// ```text
/// rec fact -> fun acc -> fun n ->
///     if n == 0 then acc else fact (acc * n) (n - 1)
/// ```
/// Instead of recursing, this function updates `acc` and `n` and re-evaluates the body.
/// `if`, `let`, and `match` preserve tail position while this loop runs. Infinite
/// `let`- or `match`-tail recursion therefore spins rather than reaching the depth guard,
/// consistent with the existing behaviour for an infinite `if`-tail loop.
///
/// The `App` arm rebuilds `current_env` from `closure_env` on every iteration. This reset
/// bounds bindings introduced by the `Let` and `Match` arms.
fn eval_with_tco(
    body: &Expr,
    initial_env: &Environment,
    rec_name: &str,
    param_names: &[String],
    closure_env: &Environment,
    rec_value: &Value,
    depth: usize,
) -> Result<Value, EvalError> {
    #[cfg(test)]
    {
        COUNT_EVAL_WITH_TCO.with(|count| count.set(count.get() + 1));
    }

    let mut current_expr: &Expr = body;
    let mut current_env = initial_env.clone();

    'tco: loop {
        spend_step()?;
        // Check if the expression is a tail call to the recursive function
        match current_expr {
            Expr::App(_, _) => {
                let (func, args) = collect_app_spine(current_expr);
                if is_tail_call_to(func, rec_name) {
                    let values = eval_spine_args(&args, &current_env, depth)?;
                    if values.len() != param_names.len() {
                        break apply_value_spine(rec_value.clone(), values, depth);
                    }
                    current_env =
                        bind_rec_params(closure_env, rec_name, rec_value, param_names, &values);
                    current_expr = body;
                    continue;
                }
                // Not a tail call to self - evaluate normally and return
                break eval_inner(current_expr, &current_env, depth);
            }
            // Handle if expressions - evaluate condition and continue with the appropriate branch
            Expr::If(cond, then_branch, else_branch) => {
                let cond_val = eval_inner(cond, &current_env, depth)?;
                match cond_val {
                    Value::Bool(true) => {
                        current_expr = then_branch.as_ref();
                    }
                    Value::Bool(false) => {
                        current_expr = else_branch.as_ref();
                    }
                    _ => {
                        return Err(EvalError::TypeError(
                            "if condition must evaluate to a boolean".to_string(),
                        ))
                    }
                }
            }
            Expr::Let(name, _, value, body) => {
                if name == rec_name {
                    break eval_inner(current_expr, &current_env, depth);
                }
                let value = eval_inner(value, &current_env, depth)?;
                current_env = current_env.extend(name.clone(), value);
                current_expr = body.as_ref();
            }
            Expr::Match(scrutinee, arms) => {
                let value = eval_inner(scrutinee, &current_env, depth)?;
                for (pattern, result) in arms {
                    if let Some(matched_env) = match_pattern(pattern, &value, &current_env) {
                        if pattern_binds(pattern, rec_name) {
                            break 'tco eval_inner(current_expr, &current_env, depth);
                        }
                        current_env = matched_env;
                        current_expr = result;
                        continue 'tco;
                    }
                }
                break Err(EvalError::PatternMatchNonExhaustive);
            }
            // For other expressions, evaluate normally and return
            _ => break eval_inner(current_expr, &current_env, depth),
        }
    }
}

/// Check if an expression is ultimately a call to the recursive function
///
/// This helper function determines whether an expression is a direct or indirect call
/// to the named recursive function. It handles nested applications like `(rec_name arg1) arg2`
/// by recursively checking the function part of applications.
///
/// # Arguments
/// * `expr` - The expression to check
/// * `rec_name` - The name of the recursive function
///
/// # Returns
/// `true` if the expression calls the recursive function, `false` otherwise
///
/// # Example
/// - `is_tail_call_to(Var("fact"), "fact")` returns `true`
/// - `is_tail_call_to(App(Var("fact"), Lit(5)), "fact")` returns `true`
/// - `is_tail_call_to(Var("other"), "fact")` returns `false`
fn is_tail_call_to(expr: &Expr, rec_name: &str) -> bool {
    match expr {
        Expr::Var(name) => name == rec_name,
        Expr::App(func, _) => is_tail_call_to(func, rec_name),
        _ => false,
    }
}

/// Collect an applicative spine as its head and source-ordered arguments.
fn collect_app_spine(expr: &Expr) -> (&Expr, Vec<&Expr>) {
    let mut args = Vec::new();
    let mut head = expr;
    while let Expr::App(func, arg) = head {
        args.push(arg.as_ref());
        head = func;
    }
    args.reverse();
    (head, args)
}

/// Peel requested parameters from a recursive closure body.
///
/// `eval_rec` has already peeled the first `fun`, so the returned list begins with
/// `rec_param`; subsequent leading `Fun` layers provide any further parameters.
fn peel_rec_params<'a>(
    rec_param: &str,
    body: &'a Expr,
    requested: usize,
) -> (Vec<String>, &'a Expr) {
    let mut params = Vec::new();
    let mut remaining = body;
    if requested == 0 {
        return (params, remaining);
    }
    params.push(rec_param.to_string());
    while params.len() < requested {
        let Expr::Fun(param, _, next_body) = remaining else {
            break;
        };
        params.push(param.clone());
        remaining = next_body;
    }
    (params, remaining)
}

fn rec_arity(body: &Expr) -> usize {
    let mut arity = 1;
    let mut remaining = body;
    while let Expr::Fun(_, _, next_body) = remaining {
        arity += 1;
        remaining = next_body;
    }
    arity
}

fn eval_spine_args(
    args: &[&Expr],
    env: &Environment,
    depth: usize,
) -> Result<Vec<Value>, EvalError> {
    args.iter().map(|arg| eval_inner(arg, env, depth)).collect()
}

fn bind_rec_params(
    closure_env: &Environment,
    rec_name: &str,
    rec_value: &Value,
    params: &[String],
    values: &[Value],
) -> Environment {
    let mut bound = closure_env.extend(rec_name.to_string(), rec_value.clone());
    for (param, value) in params.iter().zip(values) {
        bound = bound.extend(param.clone(), value.clone());
    }
    bound
}

fn pattern_binds(pattern: &Pattern, name: &str) -> bool {
    match pattern {
        Pattern::Wildcard | Pattern::Literal(_) => false,
        Pattern::Var(bound) => bound == name,
        Pattern::Tuple(patterns) => patterns.iter().any(|pattern| pattern_binds(pattern, name)),
        Pattern::Record(fields) => fields
            .iter()
            .any(|(_, pattern)| pattern_binds(pattern, name)),
        Pattern::Constructor(_, patterns) => {
            patterns.iter().any(|pattern| pattern_binds(pattern, name))
        }
    }
}

/// Extract bindings from nested let expressions
/// This walks through the AST and extracts all top-level let bindings.
/// Used by the REPL to persist function definitions across evaluations.
///
/// # Errors
///
/// Returns an error if:
/// - Evaluation of a let binding value fails
/// - A binding value causes a type error or other evaluation error
pub fn extract_bindings(expr: &Expr, env: &Environment) -> Result<Environment, EvalError> {
    match expr {
        Expr::Let(name, _ty_ann, value, body) => {
            // Evaluate the value in the current environment
            let val = eval(value, env)?;
            // Extend the environment with this binding
            let new_env = env.extend(name.clone(), val);
            // Continue extracting from the body
            extract_bindings(body, &new_env)
        }
        Expr::TypeAlias(_name, _ty_expr, body) => {
            // Type aliases don't create runtime bindings, just pass through to the body
            extract_bindings(body, env)
        }
        // If we reach anything other than a Let or TypeAlias, we're done extracting
        // Return the accumulated environment
        _ => Ok(env.clone()),
    }
}

/// Match a pattern against a value, returning an extended environment if successful
///
/// This function implements pattern matching by recursively checking if a pattern
/// matches a given value. If successful, it returns an environment extended with
/// any variable bindings from the pattern. If the match fails, it returns `None`.
///
/// # Arguments
/// * `pattern` - The pattern to match against
/// * `value` - The value to match
/// * `env` - The current environment to extend with bindings
///
/// # Returns
/// `Some(Environment)` with new bindings if the pattern matches, `None` otherwise
///
/// # Supported Patterns
/// - `Wildcard`: Matches anything without binding
/// - `Var(name)`: Matches anything and binds it to `name`
/// - `Literal(lit)`: Matches only the specific literal value
/// - `Tuple(patterns)`: Matches tuples with matching sub-patterns
/// - `Record(fields)`: Matches records with specified fields (supports partial matching)
/// - `Constructor(name, args)`: Matches sum type constructors
///
/// # Example
/// ```text
/// match_pattern(Var("x"), Int(42), env) → Some(env + {x: 42})
/// match_pattern(Literal(Int(0)), Int(0), env) → Some(env)
/// match_pattern(Literal(Int(0)), Int(1), env) → None
/// ```
fn match_pattern(pattern: &Pattern, value: &Value, env: &Environment) -> Option<Environment> {
    match pattern {
        Pattern::Wildcard => {
            // Wildcard matches anything without binding
            Some(env.clone())
        }
        Pattern::Literal(lit) => {
            // Literal pattern must match exactly
            match (lit, value) {
                (Literal::Int(n1), Value::Int(n2)) if n1 == n2 => Some(env.clone()),
                (Literal::Bool(b1), Value::Bool(b2)) if b1 == b2 => Some(env.clone()),
                (Literal::Char(c1), Value::Char(c2)) if c1 == c2 => Some(env.clone()),
                _ => None,
            }
        }
        Pattern::Var(name) => {
            // Variable pattern binds the value to the name
            Some(env.extend(name.clone(), value.clone()))
        }
        Pattern::Tuple(patterns) => {
            // Tuple pattern must match a tuple value with the same number of elements
            match value {
                Value::Tuple(values) => {
                    // Check if the number of patterns matches the number of values
                    if patterns.len() != values.len() {
                        return None;
                    }
                    // Match each pattern against corresponding value
                    let mut current_env = env.clone();
                    for (pat, val) in patterns.iter().zip(values.iter()) {
                        match match_pattern(pat, val, &current_env) {
                            Some(new_env) => current_env = new_env,
                            None => return None,
                        }
                    }
                    Some(current_env)
                }
                _ => None,
            }
        }
        Pattern::Record(pattern_fields) => {
            // Record pattern can be partial - only matches specified fields
            match value {
                Value::Record(value_fields) => {
                    let mut current_env = env.clone();

                    // Match each field in the pattern
                    for (field_name, field_pattern) in pattern_fields {
                        match value_fields.get(field_name) {
                            Some(field_value) => {
                                // Recursively match the field
                                match match_pattern(field_pattern, field_value, &current_env) {
                                    Some(new_env) => current_env = new_env,
                                    None => return None,
                                }
                            }
                            None => {
                                // Field not found in value record - pattern doesn't match
                                return None;
                            }
                        }
                    }

                    Some(current_env)
                }
                _ => None,
            }
        }
        Pattern::Constructor(pattern_ctor, pattern_args) => {
            // Constructor pattern matching
            match value {
                Value::Variant(value_ctor, value_args) => {
                    // Constructor names must match
                    if pattern_ctor != value_ctor {
                        return None;
                    }

                    // Argument counts must match
                    if pattern_args.len() != value_args.len() {
                        return None;
                    }

                    // Match each argument recursively
                    let mut current_env = env.clone();
                    for (pat, val) in pattern_args.iter().zip(value_args.iter()) {
                        match match_pattern(pat, val, &current_env) {
                            Some(new_env) => current_env = new_env,
                            None => return None,
                        }
                    }

                    Some(current_env)
                }
                _ => None,
            }
        }
    }
}

/// Evaluate an application spine (extracted from `eval` to keep its line count down).
fn eval_app(expr: &Expr, env: &Environment, depth: usize) -> Result<Value, EvalError> {
    #[cfg(test)]
    {
        COUNT_EVAL_APP.with(|count| count.set(count.get() + 1));
    }

    let (head, args) = collect_app_spine(expr);
    let function = eval_inner(head, env, depth + 1)?;
    let args = eval_spine_args(&args, env, depth + 1)?;
    apply_value_spine(function, args, depth)
}

/// Apply an evaluated function to already-evaluated arguments.
fn apply_value_spine(
    mut function: Value,
    args: Vec<Value>,
    depth: usize,
) -> Result<Value, EvalError> {
    let mut remaining = args.into_iter().peekable();
    while let Some(arg) = remaining.next() {
        function = match function {
            Value::Closure(param, body, closure_env) => {
                let bound_env = closure_env.extend(param, arg);
                apply_closure_body(&body, 0, bound_env, depth)?
            }
            Value::PeeledClosure(param, root, layers, closure_env) => {
                let bound_env = closure_env.extend(param, arg);
                apply_closure_body(&root, layers, bound_env, depth)?
            }
            Value::RecClosure(rec_name, rec_param, body, closure_env) => {
                let mut rec_args = vec![arg];
                rec_args.extend(remaining);
                return apply_rec_closure(
                    &rec_name,
                    rec_param,
                    &body,
                    &closure_env,
                    &rec_args,
                    depth,
                );
            }
            _ => {
                return Err(EvalError::TypeError(
                    "Application requires a function".to_string(),
                ))
            }
        };
    }
    Ok(function)
}

/// Descends `layers` nested `Expr::Fun` bodies from `root` by reference.
///
/// Returns `EvalError::TypeError` when `root` has fewer than `layers`
/// leading `Expr::Fun` layers.
fn descend_fun_layers(root: &Expr, layers: usize) -> Result<&Expr, EvalError> {
    let mut current = root;
    for _ in 0..layers {
        let Expr::Fun(_, _, next_body) = current else {
            return Err(EvalError::TypeError(
                "Closure parameter arity is inconsistent".to_string(),
            ));
        };
        current = next_body;
    }
    Ok(current)
}

/// Evaluates a closure body whose parameter is already bound in `bound_env`.
///
/// The body is `root` descended `layers` `Expr::Fun` layers. A body that is
/// itself a `fun` becomes a `Value::PeeledClosure` that shares `root`
/// instead of copying the inner body. That `fun` node is charged through
/// `charge_eval_entry` exactly as `eval_inner` would charge it.
fn apply_closure_body(
    root: &Rc<Expr>,
    layers: usize,
    bound_env: Environment,
    depth: usize,
) -> Result<Value, EvalError> {
    let body_depth = depth.checked_add(1).ok_or(EvalError::RecursionLimit)?;
    let body = descend_fun_layers(root, layers)?;
    if let Expr::Fun(next_param, _, _) = body {
        charge_eval_entry(body_depth)?;
        let next_layers = layers.checked_add(1).ok_or(EvalError::RecursionLimit)?;
        return Ok(Value::PeeledClosure(
            next_param.clone(),
            Rc::clone(root),
            next_layers,
            bound_env,
        ));
    }
    eval_inner(body, &bound_env, body_depth)
}

fn apply_rec_closure(
    rec_name: &str,
    rec_param: String,
    body: &Rc<Expr>,
    closure_env: &Environment,
    args: &[Value],
    depth: usize,
) -> Result<Value, EvalError> {
    let available = rec_arity(body);
    let consumed = args.len().min(available);
    let (params, remaining_body) = peel_rec_params(&rec_param, body, consumed);
    if params.len() != consumed {
        return Err(EvalError::TypeError(
            "Recursive function parameter arity is inconsistent".to_string(),
        ));
    }
    let rec_value = Value::RecClosure(
        rec_name.to_string(),
        rec_param,
        Rc::clone(body),
        closure_env.clone(),
    );
    let bound_env = bind_rec_params(
        closure_env,
        rec_name,
        &rec_value,
        &params,
        &args[..consumed],
    );

    if args.len() < available {
        let Expr::Fun(param, _, _) = remaining_body else {
            return Err(EvalError::TypeError(
                "Recursive function parameter arity is inconsistent".to_string(),
            ));
        };
        return Ok(Value::PeeledClosure(
            param.clone(),
            Rc::clone(body),
            consumed,
            bound_env,
        ));
    }

    let result = eval_with_tco(
        remaining_body,
        &bound_env,
        rec_name,
        &params,
        closure_env,
        &rec_value,
        depth,
    )?;
    apply_value_spine(result, args[consumed..].to_vec(), depth)
}

/// Evaluate a `match scrutinee with arms` expression (extracted from `eval`
/// to keep its line count down).
fn eval_match(
    scrutinee: &Expr,
    arms: &[(Pattern, Expr)],
    env: &Environment,
    depth: usize,
) -> Result<Value, EvalError> {
    // Evaluate the scrutinee expression
    let val = eval_inner(scrutinee, env, depth + 1)?;

    // Try to match against each pattern arm in order
    for (pattern, result_expr) in arms {
        if let Some(new_env) = match_pattern(pattern, &val, env) {
            // Pattern matched, evaluate the result expression with the extended environment
            return eval_inner(result_expr, &new_env, depth + 1);
        }
    }

    // No pattern matched - use the dedicated error variant
    Err(EvalError::PatternMatchNonExhaustive)
}

/// Evaluate `tuple_expr.index` (extracted from `eval` to keep its line count
/// down).
fn eval_tuple_proj(
    tuple_expr: &Expr,
    index: usize,
    env: &Environment,
    depth: usize,
) -> Result<Value, EvalError> {
    // Evaluate the tuple expression
    let tuple_val = eval_inner(tuple_expr, env, depth + 1)?;

    // Check that the value is a tuple
    match tuple_val {
        Value::Tuple(values) => {
            // Check bounds
            if index >= values.len() {
                Err(EvalError::IndexOutOfBounds(format!(
                    "Tuple index {} out of bounds for tuple of size {}",
                    index,
                    values.len()
                )))
            } else {
                Ok(values[index].clone())
            }
        }
        _ => Err(EvalError::TypeError(
            "Tuple projection requires a tuple".to_string(),
        )),
    }
}

/// Evaluate a `data Name = ... in body` declaration, registering its
/// constructors (extracted from `eval` to keep its line count down).
fn eval_type_def(
    name: &str,
    constructors: &[(String, Vec<crate::ast::TypeAnnotation>)],
    body: &Expr,
    env: &Environment,
    depth: usize,
) -> Result<Value, EvalError> {
    // Register all constructors in the environment
    let mut new_env = env.clone();

    for (ctor_name, ctor_types) in constructors {
        let ctor_info = ConstructorInfo {
            type_name: name.to_string(),
            arity: ctor_types.len(),
        };
        new_env.register_constructor(ctor_name.clone(), ctor_info);
    }

    // Evaluate body in extended environment
    eval_inner(body, &new_env, depth + 1)
}

/// The built-in `Ordering` constructors `LT`, `EQ` and `GT`, which no
/// program declares (the type checker rejects redefinitions); `None` for
/// any other name.
fn builtin_constructor(name: &str) -> Option<ConstructorInfo> {
    matches!(name, "LT" | "EQ" | "GT").then(|| ConstructorInfo {
        type_name: "Ordering".to_string(),
        arity: 0,
    })
}

/// The built-in `Show` text primitives (TM-8b): reserved `$`-prefixed
/// constructor names emitted only by generated code (the parser cannot
/// produce them). `$show_len v` and `$show_at v i` give the length and
/// `i`-th char of the `show` text of an `Int`, `Float` or `Char`;
/// `$show_string q xs` shows a whole string (see
/// `eval_show_string`). Mirrors the Core machine. Returns `Ok(None)` for any other
/// constructor name.
fn eval_show_prim(
    name: &str,
    args: &[Expr],
    env: &Environment,
    depth: usize,
) -> Result<Option<Value>, EvalError> {
    if name == parlang_core::show_text::SHOW_STRING {
        return eval_show_string(args, env, depth).map(Some);
    }
    let Some(indexed) = parlang_core::show_text::prim_shape(name) else {
        return Ok(None);
    };
    let expected = if indexed { 2 } else { 1 };
    if args.len() != expected {
        return Err(EvalError::ConstructorArityMismatch(
            name.to_string(),
            expected,
            args.len(),
        ));
    }
    let subject = eval_inner(&args[0], env, depth + 1)?;
    let text = match &subject {
        Value::Int(n) => parlang_core::show_text::int_text(*n),
        Value::Float(x) => parlang_core::show_text::float_text(*x),
        Value::Char(c) => parlang_core::show_text::char_text(*c),
        _ => {
            return Err(EvalError::TypeError(format!(
                "{name} cannot show {subject}"
            )))
        }
    };
    if !indexed {
        return parlang_core::show_text::text_len(&text)
            .map(|n| Some(Value::Int(n)))
            .ok_or_else(|| EvalError::TypeError(format!("{name}: text too long")));
    }
    let index = match eval_inner(&args[1], env, depth + 1)? {
        Value::Int(index) => index,
        other => {
            return Err(EvalError::TypeError(format!(
                "{name} expects an Int index, got {other}"
            )));
        }
    };
    parlang_core::show_text::text_at(&text, index)
        .map(|c| Some(Value::Char(c)))
        .ok_or_else(|| EvalError::IndexOutOfBounds(format!("{name} index {index}")))
}

/// The native string `show` primitive `$show_string q xs` (LB-6): evaluates
/// both arguments, walks the `List Char` `xs` in a loop and returns its
/// quoted, escaped `show` text (`parlang_core::show_text::string_text`) as a
/// list built with the constructor names of the one-char string `q`, so
/// showing a string is linear. Mirrors `apply_show_string` on the Core machine.
fn eval_show_string(args: &[Expr], env: &Environment, depth: usize) -> Result<Value, EvalError> {
    let name = parlang_core::show_text::SHOW_STRING;
    let [quote_arg, list_arg] = args else {
        return Err(EvalError::ConstructorArityMismatch(
            name.to_string(),
            2,
            args.len(),
        ));
    };
    let quote = eval_inner(quote_arg, env, depth + 1)?;
    let (cons_name, nil_name) = show_string_names(&quote)
        .ok_or_else(|| EvalError::TypeError(format!("{name} expects a one-char string")))?;
    let list = eval_inner(list_arg, env, depth + 1)?;
    let chars = show_string_chars(&list)
        .ok_or_else(|| EvalError::TypeError(format!("{name} expects a List Char")))?;
    let text = parlang_core::show_text::string_text(&chars);
    Ok(text
        .chars()
        .rev()
        .fold(Value::variant(nil_name, Vec::new()), |tail, c| {
            Value::variant(cons_name, vec![Value::Char(c), tail])
        }))
}

/// The cons and nil constructor names of the one-char string `quote`
/// (`Cons c Nil` under any names); `None` for any other shape.
fn show_string_names(quote: &Value) -> Option<(&str, &str)> {
    let Value::Variant(cons_name, fields) = quote else {
        return None;
    };
    match &fields[..] {
        [Value::Char(_), Value::Variant(nil_name, rest)] if rest.is_empty() => {
            Some((cons_name.as_str(), nil_name.as_str()))
        }
        _ => None,
    }
}

/// The chars of the `List Char` `list`, walked in a loop: a node with fields
/// `[Char c, tail]` continues and a node with no fields ends the walk; `None`
/// for any other shape.
fn show_string_chars(list: &Value) -> Option<Vec<char>> {
    let mut chars = Vec::new();
    let mut node = list;
    loop {
        let Value::Variant(_, fields) = node else {
            return None;
        };
        match &fields[..] {
            [] => return Some(chars),
            [Value::Char(c), tail] => {
                chars.push(*c);
                node = tail;
            }
            _ => return None,
        }
    }
}

/// Evaluate a sum-type constructor application (extracted from `eval` to
/// keep its line count down).
///
/// A right-nested spine such as the `Cons` chain of a string literal is
/// walked iteratively: each node is checked, its leading arguments are
/// evaluated one level deeper, its last argument is the next node at the
/// same depth, and the values are assembled bottom-up. Every nested node
/// still spends one step and is checked like the outermost one.
fn eval_constructor(
    ctor_name: &str,
    args: &[Expr],
    env: &Environment,
    depth: usize,
) -> Result<Value, EvalError> {
    let mut spine: Vec<(&str, Vec<Value>)> = Vec::new();
    let mut name = ctor_name;
    let mut node_args = args;
    let innermost = loop {
        if let Some(value) = eval_show_prim(name, node_args, env, depth)? {
            break value;
        }
        check_constructor(name, node_args.len(), env)?;
        let Some((Expr::Constructor(next_name, next_args), leading)) = node_args.split_last()
        else {
            break Value::variant(name, eval_ctor_args(node_args, env, depth)?);
        };
        spine.push((name, eval_ctor_args(leading, env, depth)?));
        spend_step()?;
        name = next_name.as_str();
        node_args = next_args.as_slice();
    };
    Ok(spine
        .into_iter()
        .rev()
        .fold(innermost, |tail, (outer, mut values)| {
            values.push(tail);
            Value::variant(outer, values)
        }))
}

/// Look up the constructor `ctor_name`, then the built-in `Ordering`
/// constructors, and check that it is applied to `given` arguments.
fn check_constructor(ctor_name: &str, given: usize, env: &Environment) -> Result<(), EvalError> {
    // Look up constructor info, then the built-in `Ordering` constructors
    let ctor_info = env
        .lookup_constructor(ctor_name)
        .cloned()
        .or_else(|| builtin_constructor(ctor_name))
        .ok_or_else(|| EvalError::UnknownConstructor(ctor_name.to_string()))?;

    // Check arity
    if given != ctor_info.arity {
        return Err(EvalError::ConstructorArityMismatch(
            ctor_name.to_string(),
            ctor_info.arity,
            given,
        ));
    }

    Ok(())
}

/// Evaluate constructor arguments left to right, one level deeper.
fn eval_ctor_args(args: &[Expr], env: &Environment, depth: usize) -> Result<Vec<Value>, EvalError> {
    args.iter()
        .map(|arg| eval_inner(arg, env, depth + 1))
        .collect()
}

/// Evaluate `rec name -> body`, producing a recursive closure (extracted
/// from `eval` to keep its line count down).
fn eval_rec(name: &str, body: &Expr, env: &Environment) -> Result<Value, EvalError> {
    // Parse the body which should be a function (fun param -> expr)
    // The recursive function can reference itself by name within its body
    match body {
        Expr::Fun(param, _ty_ann, fun_body) => {
            // Create a recursive closure that captures the function name
            Ok(Value::RecClosure(
                name.to_string(),
                param.clone(),
                Rc::new((**fun_body).clone()),
                env.clone(),
            ))
        }
        _ => Err(EvalError::TypeError(
            "rec expression body must be a function".to_string(),
        )),
    }
}

/// Evaluate a record literal `{ field: expr, ... }` (extracted from `eval`
/// to keep its line count down).
fn eval_record(
    fields: &[(String, Expr)],
    env: &Environment,
    depth: usize,
) -> Result<Value, EvalError> {
    // Evaluate all field expressions and build the record
    let mut record = HashMap::new();

    for (name, expr) in fields {
        let value = eval_inner(expr, env, depth + 1)?;
        record.insert(name.clone(), value);
    }

    Ok(Value::record(record))
}

/// Evaluate `record_expr.field_name` (extracted from `eval` to keep its
/// line count down).
fn eval_field_access(
    record_expr: &Expr,
    field_name: &str,
    env: &Environment,
    depth: usize,
) -> Result<Value, EvalError> {
    // Evaluate the record expression
    let record_value = eval_inner(record_expr, env, depth + 1)?;

    // Check that the value is a record and access the field
    match record_value {
        Value::Record(fields) => fields.get(field_name).cloned().ok_or_else(|| {
            let mut available: Vec<String> = fields.keys().cloned().collect();
            available.sort();
            EvalError::FieldNotFound(field_name.to_string(), available)
        }),
        other => Err(EvalError::RecordExpected(format!("{other:?}"))),
    }
}

/// Evaluate `if cond then then_branch else else_branch` (extracted from
/// `eval` to keep its line count down).
fn eval_if(
    cond: &Expr,
    then_branch: &Expr,
    else_branch: &Expr,
    env: &Environment,
    depth: usize,
) -> Result<Value, EvalError> {
    let cond_val = eval_inner(cond, env, depth + 1)?;
    match cond_val {
        Value::Bool(true) => eval_inner(then_branch, env, depth + 1),
        Value::Bool(false) => eval_inner(else_branch, env, depth + 1),
        _ => Err(EvalError::TypeError(
            "If condition must be a boolean".to_string(),
        )),
    }
}

/// Evaluate an expression in an environment
///
/// # Errors
///
/// Returns an error if:
/// - A variable is unbound (not found in the environment)
/// - A type error occurs (e.g., applying a non-function, or arithmetic on non-integers)
/// - Division by zero is attempted
/// - A pattern match fails (no pattern matches the scrutinee)
/// - Loading a library file fails
/// - A tuple projection index is out of bounds
pub fn eval(expr: &Expr, env: &Environment) -> Result<Value, EvalError> {
    eval_inner(expr, env, 0)
}

/// Charges one evaluation node at `depth`, exactly as `eval_inner` does on
/// entry: the recursion-limit check, one step of fuel, and the test-only
/// maximum-depth and entry counters.
fn charge_eval_entry(depth: usize) -> Result<(), EvalError> {
    #[cfg(test)]
    let max_depth = EVAL_DEPTH_LIMIT_OVERRIDE
        .with(Cell::get)
        .unwrap_or(DEFAULT_MAX_EVAL_DEPTH);
    #[cfg(not(test))]
    let max_depth = DEFAULT_MAX_EVAL_DEPTH;

    if depth >= max_depth {
        return Err(EvalError::RecursionLimit);
    }
    spend_step()?;
    #[cfg(test)]
    {
        MAX_EVAL_DEPTH.with(|max_depth| max_depth.set(max_depth.get().max(depth)));
        COUNT_EVAL_INNER.with(|count| count.set(count.get() + 1));
    }
    Ok(())
}

// `extract_bindings` and `extend_env_with_program` re-enter through public `eval`
// at depth zero; deeply nested top-level lets remain out of scope.
fn eval_inner(expr: &Expr, env: &Environment, depth: usize) -> Result<Value, EvalError> {
    charge_eval_entry(depth)?;
    #[cfg(test)]
    {
        // This is the sole stack-pointer probe site. Debug/test measurements use it to avoid
        // comparing distinct evaluator-frame layouts.
        let stack_probe = depth;
        let stack_pointer = std::hint::black_box(&raw const stack_probe as usize);
        STACK_POINTER_MEASUREMENT_ACTIVE.with(|active| {
            if active.get() {
                ENTRY_STACK_POINTER.with(|entry| {
                    if entry.get().is_none() {
                        entry.set(Some(stack_pointer));
                    }
                });
                DEEPEST_STACK_POINTER.with(|deepest| {
                    deepest.set(Some(
                        deepest
                            .get()
                            .map_or(stack_pointer, |current| current.min(stack_pointer)),
                    ));
                });
            }
        });
    }

    match expr {
        Expr::Int(n) => Ok(Value::Int(*n)),
        Expr::Bool(b) => Ok(Value::Bool(*b)),
        Expr::Char(c) => Ok(Value::Char(*c)),
        Expr::Float(f) => Ok(Value::Float(*f)),

        Expr::Var(name) => env
            .lookup(name)
            .cloned()
            .ok_or_else(|| EvalError::UnboundVariable(name.clone())),

        Expr::BinOp(op, left, right) => {
            let left_val = eval_inner(left, env, depth + 1)?;
            let right_val = eval_inner(right, env, depth + 1)?;
            eval_binop(*op, left_val, right_val)
        }

        Expr::Neg(operand) => eval_neg(eval_inner(operand, env, depth + 1)?),

        Expr::If(cond, then_branch, else_branch) => {
            eval_if(cond, then_branch, else_branch, env, depth)
        }

        Expr::Let(name, _ty_ann, value, body) => {
            let val = eval_inner(value, env, depth + 1)?;
            let new_env = env.extend(name.clone(), val);
            eval_inner(body, &new_env, depth + 1)
        }

        Expr::Fun(param, _ty_ann, body) => Ok(Value::Closure(
            param.clone(),
            Rc::new((**body).clone()),
            env.clone(),
        )),

        Expr::App(_, _) => eval_app(expr, env, depth),

        Expr::Rec(name, body) => eval_rec(name, body, env),

        Expr::Match(scrutinee, arms) => eval_match(scrutinee, arms, env, depth),

        Expr::Tuple(elements) => {
            // Evaluate all elements of the tuple
            let mut values = Vec::new();
            for elem in elements {
                values.push(eval_inner(elem, env, depth + 1)?);
            }
            Ok(Value::tuple(values))
        }

        Expr::TupleProj(tuple_expr, index) => eval_tuple_proj(tuple_expr, *index, env, depth),

        Expr::TypeAlias(_name, _ty_expr, body) => {
            // Type aliases are transparent at runtime - they're only used during type checking
            // We simply evaluate the body in the current environment
            eval_inner(body, env, depth + 1)
        }

        Expr::Record(fields) => eval_record(fields, env, depth),

        Expr::FieldAccess(record_expr, field_name) => {
            eval_field_access(record_expr, field_name, env, depth)
        }

        Expr::TypeDef {
            name,
            type_params: _,
            constructors,
            body,
        } => eval_type_def(name, constructors, body, env, depth),

        Expr::Constructor(ctor_name, args) => eval_constructor(ctor_name, args, env, depth),
    }
}

thread_local! {
    /// Remaining surface evaluation steps on this thread; `None` is unlimited.
    ///
    /// A thread-local is sound here: each surface run happens on one
    /// evaluator thread (`run_on_evaluator_stack` or the REPL worker), the
    /// `Rc`-based `Environment` never crosses threads, and
    /// `StepBudgetGuard` restores the previous budget on every exit path.
    static STEP_BUDGET: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Spends one evaluation step from this thread's budget.
fn spend_step() -> Result<(), EvalError> {
    STEP_BUDGET.with(|budget| match budget.get() {
        None => Ok(()),
        Some(remaining) => {
            let left = remaining.checked_sub(1).ok_or(EvalError::StepLimit)?;
            budget.set(Some(left));
            Ok(())
        }
    })
}

/// Restores the step budget that was in force before it was installed.
struct StepBudgetGuard {
    previous: Option<usize>,
}

impl Drop for StepBudgetGuard {
    fn drop(&mut self) {
        STEP_BUDGET.with(|budget| budget.set(self.previous));
    }
}

/// Installs `fuel` as this thread's step budget until the guard drops.
fn install_step_budget(fuel: Option<usize>) -> StepBudgetGuard {
    let previous = STEP_BUDGET.with(|budget| budget.replace(fuel));
    StepBudgetGuard { previous }
}

/// Like [`eval_program`], but allows at most `fuel` evaluation steps (each
/// `eval_inner` entry and each tail-call loop iteration) when `fuel` is
/// `Some`; `None` is unlimited.
///
/// # Errors
///
/// The errors of [`eval_program`], plus [`EvalError::StepLimit`] when the
/// budget runs out.
pub fn eval_program_with_fuel(
    program: &Program,
    env: &Environment,
    fuel: Option<usize>,
) -> Result<Value, EvalError> {
    eval_program_with_env_and_fuel(program, env, fuel).map(|(value, _)| value)
}

/// Like [`eval_program_with_env`], with the step budget of
/// [`eval_program_with_fuel`].
///
/// # Errors
///
/// The errors of [`eval_program_with_env`], plus [`EvalError::StepLimit`]
/// when the budget runs out.
pub fn eval_program_with_env_and_fuel(
    program: &Program,
    env: &Environment,
    fuel: Option<usize>,
) -> Result<(Value, Environment), EvalError> {
    let _guard = install_step_budget(fuel);
    eval_program_with_env(program, env)
}

/// Evaluate a top-level program by threading declaration bindings into the environment.
///
/// # Errors
///
/// Returns an `EvalError` if a declaration or the trailing body cannot be evaluated.
pub fn eval_program(program: &Program, env: &Environment) -> Result<Value, EvalError> {
    eval_program_with_env(program, env).map(|(value, _)| value)
}

/// Evaluate a top-level program and return its persistent environment.
///
/// # Errors
///
/// Returns an `EvalError` if a declaration or the trailing body cannot be evaluated.
pub fn eval_program_with_env(
    program: &Program,
    env: &Environment,
) -> Result<(Value, Environment), EvalError> {
    let current_env = extend_env_with_program(program, env)?;
    let value = match &program.body {
        Some(body) => eval(body, &current_env),
        None => Ok(Value::Int(0)),
    }?;
    Ok((value, current_env))
}

/// Extend an environment with the evaluated declarations of a top-level program.
///
/// # Errors
///
/// Returns an `EvalError` if evaluating a declaration value fails.
pub fn extend_env_with_program(
    program: &Program,
    env: &Environment,
) -> Result<Environment, EvalError> {
    let mut current_env = env.clone();

    // Constructors must all be registered before evaluating any declarations:
    // every subsequent `extend` creates a child frame that shares this frame.
    // Main programs and REPL entries are typechecked first, which rejects duplicate
    // declarations. Loaded libraries bypass typechecking, so duplicates there retain
    // the existing last-writer-wins runtime behaviour.
    for decl in &program.decls {
        if let Decl::Data {
            name, constructors, ..
        } = decl
        {
            for (constructor_name, payload_types) in constructors {
                current_env.register_constructor(
                    constructor_name.clone(),
                    ConstructorInfo {
                        type_name: name.clone(),
                        arity: payload_types.len(),
                    },
                );
            }
        }
    }

    for decl in &program.decls {
        match decl {
            Decl::Let { name, value, .. } => {
                let value = eval(value, &current_env)?;
                current_env = current_env.extend(name.clone(), value);
            }
            Decl::Data { .. }
            | Decl::TypeAlias { .. }
            | Decl::Fixity { .. }
            | Decl::Module { .. } => {}
            Decl::Import(import) => {
                return Err(EvalError::UnresolvedImport(format!(
                    "unresolved import \"{}\": imports are linked by the module loader",
                    import.path
                )));
            }
            Decl::Class { name, .. } => {
                return Err(EvalError::ClassesNotExecutable(format!("class {name}")));
            }
            Decl::Instance { class, .. } => {
                return Err(EvalError::ClassesNotExecutable(format!("instance {class}")));
            }
        }
    }
    match &program.body {
        Some(body) => extract_bindings(body, &current_env),
        None => Ok(current_env),
    }
}

/// Evaluate prefix negation: checked on `Int` (negating `i64::MIN` is an
/// overflow error), and `f * -1.0` on `Float`. The float formula is exactly
/// the one the Core lowering in `elaborate.rs` uses, so both evaluators agree
/// on the sign bit of every result, including zero and `NaN`.
fn eval_neg(value: Value) -> Result<Value, EvalError> {
    match value {
        Value::Int(n) => n
            .checked_neg()
            .map(Value::Int)
            .ok_or_else(|| EvalError::TypeError("Integer overflow in negation".to_string())),
        // `f * -1.0` must stay exactly as written: it has to stay bit-identical
        // to the Core lowering in `elaborate.rs` (`e * -1.0`, see the doc
        // comment above). `cargo clippy --fix` would otherwise silently
        // rewrite this to `-f`, which is not guaranteed bit-identical for
        // `NaN`.
        #[allow(clippy::neg_multiply)]
        Value::Float(f) => Ok(Value::Float(f * -1.0)),
        other => Err(EvalError::TypeError(format!("Cannot negate {other}"))),
    }
}

/// Evaluate a binary operation
fn eval_binop(op: BinOp, left: Value, right: Value) -> Result<Value, EvalError> {
    match (op, left, right) {
        // Arithmetic operations with overflow checking for Int
        (BinOp::Add, Value::Int(a), Value::Int(b)) => a
            .checked_add(b)
            .map(Value::Int)
            .ok_or_else(|| EvalError::TypeError("Integer overflow in addition".to_string())),
        (BinOp::Sub, Value::Int(a), Value::Int(b)) => a
            .checked_sub(b)
            .map(Value::Int)
            .ok_or_else(|| EvalError::TypeError("Integer overflow in subtraction".to_string())),
        (BinOp::Mul, Value::Int(a), Value::Int(b)) => a
            .checked_mul(b)
            .map(Value::Int)
            .ok_or_else(|| EvalError::TypeError("Integer overflow in multiplication".to_string())),
        (BinOp::Div, Value::Int(a), Value::Int(b)) => {
            if b == 0 {
                Err(EvalError::DivisionByZero)
            } else {
                a.checked_div(b)
                    .map(Value::Int)
                    .ok_or_else(|| EvalError::TypeError("Integer overflow in division".to_string()))
            }
        }

        // Arithmetic operations for Float
        (BinOp::Add, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a + b)),
        (BinOp::Sub, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a - b)),
        (BinOp::Mul, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a * b)),
        (BinOp::Div, Value::Float(a), Value::Float(b)) => {
            if b == 0.0 {
                Err(EvalError::DivisionByZero)
            } else {
                Ok(Value::Float(a / b))
            }
        }

        // Comparison operations for Int
        (BinOp::Eq, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a == b)),
        (BinOp::Neq, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a != b)),
        (BinOp::Lt, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a < b)),
        (BinOp::Le, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a <= b)),
        (BinOp::Gt, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a > b)),
        (BinOp::Ge, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a >= b)),

        // Comparison operations for Float
        // Bit-exact comparison (not epsilon-based): ParLang's == on floats is
        // defined as exact equality, mirroring parlang-core's eval_eq approach.
        (BinOp::Eq, Value::Float(a), Value::Float(b)) => {
            Ok(Value::Bool(a.to_bits() == b.to_bits()))
        }
        (BinOp::Neq, Value::Float(a), Value::Float(b)) => {
            Ok(Value::Bool(a.to_bits() != b.to_bits()))
        }
        (BinOp::Lt, Value::Float(a), Value::Float(b)) => Ok(Value::Bool(a < b)),
        (BinOp::Le, Value::Float(a), Value::Float(b)) => Ok(Value::Bool(a <= b)),
        (BinOp::Gt, Value::Float(a), Value::Float(b)) => Ok(Value::Bool(a > b)),
        (BinOp::Ge, Value::Float(a), Value::Float(b)) => Ok(Value::Bool(a >= b)),

        // Comparison operations for Bool
        (BinOp::Eq, Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(a == b)),
        (BinOp::Neq, Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(a != b)),

        // Comparison operations for Char
        (BinOp::Eq, Value::Char(a), Value::Char(b)) => Ok(Value::Bool(a == b)),
        (BinOp::Neq, Value::Char(a), Value::Char(b)) => Ok(Value::Bool(a != b)),
        (BinOp::Lt, Value::Char(a), Value::Char(b)) => Ok(Value::Bool(a < b)),
        (BinOp::Le, Value::Char(a), Value::Char(b)) => Ok(Value::Bool(a <= b)),
        (BinOp::Gt, Value::Char(a), Value::Char(b)) => Ok(Value::Bool(a > b)),
        (BinOp::Ge, Value::Char(a), Value::Char(b)) => Ok(Value::Bool(a >= b)),

        (op, left, right) => Err(EvalError::TypeError(format!(
            "Type error in binary operation {op:?}: cannot apply to {left:?} and {right:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses `src` as a program for the step-limit tests.
    fn fuel_program(src: &str) -> Program {
        crate::parser::parse_program(src).expect("step-limit test program parses")
    }

    #[test]
    fn evaluator_stack_error_display_and_source() {
        let spawn = EvaluatorStackError::Spawn(std::io::Error::other("no threads"));
        let spawn_text = "failed to spawn evaluator worker: no threads";
        assert_eq!(spawn.to_string(), spawn_text);
        assert!(std::error::Error::source(&spawn).is_some());
        let named = EvaluatorStackError::WorkerPanicked(Some("boom".to_string()));
        assert_eq!(named.to_string(), "evaluator worker panicked: boom");
        assert!(std::error::Error::source(&named).is_none());
        let silent = EvaluatorStackError::WorkerPanicked(None);
        assert_eq!(silent.to_string(), "evaluator worker panicked");
    }

    #[test]
    fn worker_panic_with_str_payload_is_recovered() {
        let result = run_on_evaluator_stack(|| -> usize { panic!("boom") });
        let text = result.unwrap_err().to_string();
        assert_eq!(text, "evaluator worker panicked: boom");
    }

    #[test]
    fn worker_panic_with_string_payload_is_recovered() {
        let reason = "boom";
        let result = run_on_evaluator_stack(move || -> usize { panic!("{reason}") });
        let text = result.unwrap_err().to_string();
        assert_eq!(text, "evaluator worker panicked: boom");
    }

    #[test]
    fn worker_panic_with_opaque_payload_has_no_message() {
        let result = run_on_evaluator_stack(|| -> usize { std::panic::panic_any(42_i32) });
        let text = result.unwrap_err().to_string();
        assert_eq!(text, "evaluator worker panicked");
    }

    #[test]
    fn long_string_literal_evaluates_past_the_depth_limit() {
        let src = format!(
            "data List a = Nil | Cons a (List a);\n\"{}\"",
            "x".repeat(5_000)
        );
        let counted = run_on_evaluator_stack(move || {
            let program = fuel_program(&src);
            let mut node =
                eval_program(&program, &Environment::new()).map_err(|error| error.to_string())?;
            let mut length = 0_usize;
            while let Value::Variant(name, fields) = node {
                if name != "Cons" {
                    break;
                }
                node = fields
                    .last()
                    .cloned()
                    .ok_or_else(|| "Cons without a tail".to_string())?;
                length += 1;
            }
            Ok::<usize, String>(length)
        })
        .expect("the evaluator worker runs");
        assert_eq!(counted, Ok(5_000));
    }

    #[test]
    fn step_limit_stops_a_tail_recursive_loop() {
        let src = "let spin = rec f -> fun n -> if n < 0 then 0 else f (n + 1);\nspin 0";
        let program = fuel_program(src);
        let result = eval_program_with_fuel(&program, &Environment::new(), Some(10_000));
        assert_eq!(result, Err(EvalError::StepLimit));
    }

    #[test]
    fn ample_fuel_matches_unlimited_evaluation() {
        let src = "let sum = rec f -> fun acc -> fun n -> if n == 0 then acc else f (acc + n) (n - 1);\nsum 0 100";
        let program = fuel_program(src);
        let unlimited = eval_program(&program, &Environment::new());
        assert_eq!(unlimited, Ok(Value::Int(5050)));
        let ample = eval_program_with_fuel(&program, &Environment::new(), Some(1_000_000));
        assert_eq!(ample, unlimited);
        let none = eval_program_with_fuel(&program, &Environment::new(), None);
        assert_eq!(none, unlimited);
    }

    #[test]
    fn step_budget_is_restored_after_a_fuelled_run() {
        let program = fuel_program("1 + 2");
        let starved = eval_program_with_fuel(&program, &Environment::new(), Some(0));
        assert_eq!(starved, Err(EvalError::StepLimit));
        assert_eq!(
            eval_program(&program, &Environment::new()),
            Ok(Value::Int(3))
        );
    }

    #[test]
    fn show_text_primitives_evaluate() {
        let env = Environment::new();
        let show =
            |name: &str, args: Vec<Expr>| eval(&Expr::Constructor(name.to_string(), args), &env);
        assert_eq!(show("$show_len", vec![Expr::Int(-5)]), Ok(Value::Int(2)));
        assert_eq!(
            show("$show_at", vec![Expr::Int(-5), Expr::Int(0)]),
            Ok(Value::Char('-'))
        );
        assert_eq!(show("$show_len", vec![Expr::Float(1.0)]), Ok(Value::Int(3)));
        assert_eq!(
            show("$show_at", vec![Expr::Char('a'), Expr::Int(0)]),
            Ok(Value::Char('\''))
        );
        assert_eq!(show("$show_len", vec![Expr::Char('\n')]), Ok(Value::Int(4)));

        assert!(matches!(
            show("$show_at", vec![Expr::Int(7), Expr::Int(1)]),
            Err(EvalError::IndexOutOfBounds(_))
        ));

        // `$` is an operator character: source text cannot name these primitives.
        assert!(crate::parser::parse_expr("$show_len 1").is_err());
    }

    #[test]
    fn show_string_primitive_evaluates() {
        let chars = |text: &str| {
            text.chars()
                .rev()
                .fold(Value::variant("#prelude.Nil", Vec::new()), |tail, c| {
                    Value::variant("#prelude.Cons", vec![Value::Char(c), tail])
                })
        };
        let env = Environment::new()
            .extend("q".to_string(), chars("\""))
            .extend("xs".to_string(), chars("hi\"\\\n"))
            .extend("none".to_string(), chars(""))
            .extend("n".to_string(), Value::Int(1));
        let show = |names: &[&str]| {
            let args = names
                .iter()
                .map(|name| Expr::Var((*name).to_string()))
                .collect();
            eval(&Expr::Constructor("$show_string".to_string(), args), &env)
        };
        assert_eq!(show(&["q", "xs"]), Ok(chars("\"hi\\\"\\\\\\n\"")));
        assert_eq!(show(&["q", "none"]), Ok(chars("\"\"")));
        assert!(matches!(show(&["q", "n"]), Err(EvalError::TypeError(_))));
        assert!(matches!(show(&["n", "xs"]), Err(EvalError::TypeError(_))));
        assert!(matches!(
            show(&["q"]),
            Err(EvalError::ConstructorArityMismatch(..))
        ));
    }

    #[test]
    fn test_eval_int() {
        let env = Environment::new();
        assert_eq!(eval(&Expr::Int(42), &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_bool() {
        let env = Environment::new();
        assert_eq!(eval(&Expr::Bool(true), &env), Ok(Value::Bool(true)));
    }

    #[test]
    fn test_eval_binop() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Add, Box::new(Expr::Int(1)), Box::new(Expr::Int(2)));
        assert_eq!(eval(&expr, &env), Ok(Value::Int(3)));
    }

    #[test]
    fn test_eval_let() {
        let env = Environment::new();
        let expr = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(42)),
            Box::new(Expr::Var("x".to_string())),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_if() {
        let env = Environment::new();
        let expr = Expr::If(
            Box::new(Expr::Bool(true)),
            Box::new(Expr::Int(1)),
            Box::new(Expr::Int(2)),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(1)));
    }

    #[test]
    fn test_eval_fun_and_app() {
        let env = Environment::new();
        // (fun x -> x + 1) 41
        let expr = Expr::App(
            Box::new(Expr::Fun(
                "x".to_string(),
                None,
                Box::new(Expr::BinOp(
                    BinOp::Add,
                    Box::new(Expr::Var("x".to_string())),
                    Box::new(Expr::Int(1)),
                )),
            )),
            Box::new(Expr::Int(41)),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_unbound_var() {
        let env = Environment::new();
        let expr = Expr::Var("x".to_string());
        assert!(matches!(
            eval(&expr, &env),
            Err(EvalError::UnboundVariable(_))
        ));
    }

    // Test all arithmetic operations
    #[test]
    fn test_eval_add() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Add, Box::new(Expr::Int(10)), Box::new(Expr::Int(32)));
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_sub() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Sub, Box::new(Expr::Int(50)), Box::new(Expr::Int(8)));
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_mul() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Mul, Box::new(Expr::Int(6)), Box::new(Expr::Int(7)));
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_div() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Div, Box::new(Expr::Int(84)), Box::new(Expr::Int(2)));
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_div_by_zero() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Div, Box::new(Expr::Int(42)), Box::new(Expr::Int(0)));
        assert_eq!(eval(&expr, &env), Err(EvalError::DivisionByZero));
    }

    // Test all comparison operations
    #[test]
    fn test_eval_eq_true() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Eq, Box::new(Expr::Int(42)), Box::new(Expr::Int(42)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(true)));
    }

    #[test]
    fn test_eval_eq_false() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Eq, Box::new(Expr::Int(42)), Box::new(Expr::Int(43)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(false)));
    }

    #[test]
    fn test_eval_neq_true() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Neq, Box::new(Expr::Int(42)), Box::new(Expr::Int(43)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(true)));
    }

    #[test]
    fn test_eval_neq_false() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Neq, Box::new(Expr::Int(42)), Box::new(Expr::Int(42)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(false)));
    }

    #[test]
    fn test_eval_lt_true() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Lt, Box::new(Expr::Int(3)), Box::new(Expr::Int(5)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(true)));
    }

    #[test]
    fn test_eval_lt_false() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Lt, Box::new(Expr::Int(5)), Box::new(Expr::Int(3)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(false)));
    }

    #[test]
    fn test_eval_le_true() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Le, Box::new(Expr::Int(3)), Box::new(Expr::Int(5)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(true)));
    }

    #[test]
    fn test_eval_le_equal() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Le, Box::new(Expr::Int(5)), Box::new(Expr::Int(5)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(true)));
    }

    #[test]
    fn test_eval_gt_true() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Gt, Box::new(Expr::Int(5)), Box::new(Expr::Int(3)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(true)));
    }

    #[test]
    fn test_eval_gt_false() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Gt, Box::new(Expr::Int(3)), Box::new(Expr::Int(5)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(false)));
    }

    #[test]
    fn test_eval_ge_true() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Ge, Box::new(Expr::Int(5)), Box::new(Expr::Int(3)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(true)));
    }

    #[test]
    fn test_eval_ge_equal() {
        let env = Environment::new();
        let expr = Expr::BinOp(BinOp::Ge, Box::new(Expr::Int(5)), Box::new(Expr::Int(5)));
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(true)));
    }

    // Test boolean comparisons
    #[test]
    fn test_eval_bool_eq() {
        let env = Environment::new();
        let expr = Expr::BinOp(
            BinOp::Eq,
            Box::new(Expr::Bool(true)),
            Box::new(Expr::Bool(true)),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(true)));
    }

    #[test]
    fn test_eval_bool_neq() {
        let env = Environment::new();
        let expr = Expr::BinOp(
            BinOp::Neq,
            Box::new(Expr::Bool(true)),
            Box::new(Expr::Bool(false)),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Bool(true)));
    }

    // Test if-then-else
    #[test]
    fn test_eval_if_true_branch() {
        let env = Environment::new();
        let expr = Expr::If(
            Box::new(Expr::Bool(true)),
            Box::new(Expr::Int(42)),
            Box::new(Expr::Int(0)),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_if_false_branch() {
        let env = Environment::new();
        let expr = Expr::If(
            Box::new(Expr::Bool(false)),
            Box::new(Expr::Int(0)),
            Box::new(Expr::Int(42)),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_if_with_comparison() {
        let env = Environment::new();
        // if 5 > 3 then 100 else 0
        let expr = Expr::If(
            Box::new(Expr::BinOp(
                BinOp::Gt,
                Box::new(Expr::Int(5)),
                Box::new(Expr::Int(3)),
            )),
            Box::new(Expr::Int(100)),
            Box::new(Expr::Int(0)),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(100)));
    }

    #[test]
    fn test_eval_if_non_bool_condition() {
        let env = Environment::new();
        let expr = Expr::If(
            Box::new(Expr::Int(42)),
            Box::new(Expr::Int(1)),
            Box::new(Expr::Int(2)),
        );
        assert!(matches!(eval(&expr, &env), Err(EvalError::TypeError(_))));
    }

    // Test let bindings
    #[test]
    fn test_eval_let_simple() {
        let env = Environment::new();
        let expr = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(42)),
            Box::new(Expr::Var("x".to_string())),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_let_with_expression() {
        let env = Environment::new();
        // let x = 10 in x + 32
        let expr = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(10)),
            Box::new(Expr::BinOp(
                BinOp::Add,
                Box::new(Expr::Var("x".to_string())),
                Box::new(Expr::Int(32)),
            )),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_nested_let() {
        let env = Environment::new();
        // let x = 1 in let y = 2 in x + y
        let expr = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(1)),
            Box::new(Expr::Let(
                "y".to_string(),
                None,
                Box::new(Expr::Int(2)),
                Box::new(Expr::BinOp(
                    BinOp::Add,
                    Box::new(Expr::Var("x".to_string())),
                    Box::new(Expr::Var("y".to_string())),
                )),
            )),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(3)));
    }

    #[test]
    fn test_eval_let_shadowing() {
        let env = Environment::new();
        // let x = 1 in let x = 2 in x
        let expr = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(1)),
            Box::new(Expr::Let(
                "x".to_string(),
                None,
                Box::new(Expr::Int(2)),
                Box::new(Expr::Var("x".to_string())),
            )),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(2)));
    }

    // Test functions and closures
    #[test]
    fn test_eval_fun_creates_closure() {
        let env = Environment::new();
        let expr = Expr::Fun("x".to_string(), None, Box::new(Expr::Var("x".to_string())));
        let result = eval(&expr, &env);
        assert!(matches!(result, Ok(Value::Closure(_, _, _))));
    }

    #[test]
    fn test_eval_simple_app() {
        let env = Environment::new();
        // (fun x -> x) 42
        let expr = Expr::App(
            Box::new(Expr::Fun(
                "x".to_string(),
                None,
                Box::new(Expr::Var("x".to_string())),
            )),
            Box::new(Expr::Int(42)),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_app_with_operation() {
        let env = Environment::new();
        // (fun x -> x + 1) 41
        let expr = Expr::App(
            Box::new(Expr::Fun(
                "x".to_string(),
                None,
                Box::new(Expr::BinOp(
                    BinOp::Add,
                    Box::new(Expr::Var("x".to_string())),
                    Box::new(Expr::Int(1)),
                )),
            )),
            Box::new(Expr::Int(41)),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_curried_function() {
        let env = Environment::new();
        // (fun x -> fun y -> x + y) 40 2
        let expr = Expr::App(
            Box::new(Expr::App(
                Box::new(Expr::Fun(
                    "x".to_string(),
                    None,
                    Box::new(Expr::Fun(
                        "y".to_string(),
                        None,
                        Box::new(Expr::BinOp(
                            BinOp::Add,
                            Box::new(Expr::Var("x".to_string())),
                            Box::new(Expr::Var("y".to_string())),
                        )),
                    )),
                )),
                Box::new(Expr::Int(40)),
            )),
            Box::new(Expr::Int(2)),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_closure_captures_environment() {
        let env = Environment::new();
        // let x = 10 in (fun y -> x + y) 32
        let expr = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(10)),
            Box::new(Expr::App(
                Box::new(Expr::Fun(
                    "y".to_string(),
                    None,
                    Box::new(Expr::BinOp(
                        BinOp::Add,
                        Box::new(Expr::Var("x".to_string())),
                        Box::new(Expr::Var("y".to_string())),
                    )),
                )),
                Box::new(Expr::Int(32)),
            )),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_app_non_function() {
        let env = Environment::new();
        let expr = Expr::App(Box::new(Expr::Int(42)), Box::new(Expr::Int(1)));
        assert!(matches!(eval(&expr, &env), Err(EvalError::TypeError(_))));
    }

    // Test type errors
    #[test]
    fn test_eval_type_error_add_bool() {
        let env = Environment::new();
        let expr = Expr::BinOp(
            BinOp::Add,
            Box::new(Expr::Int(1)),
            Box::new(Expr::Bool(true)),
        );
        assert!(matches!(eval(&expr, &env), Err(EvalError::TypeError(_))));
    }

    #[test]
    fn test_eval_type_error_compare_different_types() {
        let env = Environment::new();
        let expr = Expr::BinOp(
            BinOp::Lt,
            Box::new(Expr::Int(1)),
            Box::new(Expr::Bool(true)),
        );
        assert!(matches!(eval(&expr, &env), Err(EvalError::TypeError(_))));
    }

    // Test Environment methods
    #[test]
    fn test_environment_new() {
        let env = Environment::new();
        assert_eq!(env.lookup("x"), None);
    }

    #[test]
    fn test_environment_bind() {
        let mut env = Environment::new();
        env.bind("x".to_string(), Value::Int(42));
        assert_eq!(env.lookup("x"), Some(&Value::Int(42)));
    }

    #[test]
    fn test_environment_lookup_none() {
        let env = Environment::new();
        assert_eq!(env.lookup("nonexistent"), None);
    }

    #[test]
    fn test_environment_extend() {
        let env = Environment::new();
        let new_env = env.extend("x".to_string(), Value::Int(42));
        assert_eq!(new_env.lookup("x"), Some(&Value::Int(42)));
        assert_eq!(env.lookup("x"), None); // Original unchanged
    }

    #[test]
    fn test_environment_extend_shadowing() {
        let mut env = Environment::new();
        env.bind("x".to_string(), Value::Int(1));
        let new_env = env.extend("x".to_string(), Value::Int(2));
        assert_eq!(new_env.lookup("x"), Some(&Value::Int(2)));
        assert_eq!(env.lookup("x"), Some(&Value::Int(1)));
    }

    #[test]
    fn test_environment_default() {
        let env = Environment::default();
        assert_eq!(env.lookup("x"), None);
    }

    // Test Value Display implementation
    #[test]
    fn test_value_display_int() {
        assert_eq!(format!("{}", Value::Int(42)), "42");
        assert_eq!(format!("{}", Value::Int(-10)), "-10");
    }

    #[test]
    fn test_value_display_bool() {
        assert_eq!(format!("{}", Value::Bool(true)), "true");
        assert_eq!(format!("{}", Value::Bool(false)), "false");
    }

    #[test]
    fn test_value_display_closure() {
        let env = Environment::new();
        let closure = Value::Closure("x".to_string(), Rc::new(Expr::Var("x".to_string())), env);
        assert_eq!(format!("{closure}"), "<function x>");
    }

    /// Cloning a `Value::Closure` shares its body through `Rc`.
    #[test]
    fn cloned_closure_shares_its_body() -> Result<(), String> {
        let expr = crate::parser::parse_expr("fun x -> x + 1")?;
        let closure = eval(&expr, &Environment::new()).map_err(|err| err.to_string())?;
        let copy = closure.clone();
        assert!(matches!(
            (&closure, &copy),
            (Value::Closure(_, left, _), Value::Closure(_, right, _)) if Rc::ptr_eq(left, right)
        ));
        Ok(())
    }

    /// A recursive closure with a shared body still recurses correctly.
    #[test]
    fn shared_rec_closure_computes_factorial() -> Result<(), String> {
        let source =
            "let factorial = rec f -> fun n -> if n == 0 then 1 else n * f (n - 1) in factorial 10";
        let expr = crate::parser::parse_expr(source)?;
        assert!(matches!(
            eval(&expr, &Environment::new()),
            Ok(Value::Int(3_628_800))
        ));
        Ok(())
    }

    // Test EvalError Display implementation
    #[test]
    fn test_eval_error_display_unbound_var() {
        let err = EvalError::UnboundVariable("x".to_string());
        assert_eq!(format!("{err}"), "Unbound variable: x");
    }

    #[test]
    fn test_eval_error_display_type_error() {
        let err = EvalError::TypeError("test error".to_string());
        assert_eq!(format!("{err}"), "Type error: test error");
    }

    #[test]
    fn test_eval_error_display_division_by_zero() {
        let err = EvalError::DivisionByZero;
        assert_eq!(format!("{err}"), "Division by zero");
    }

    #[test]
    fn measures_stack_bytes_per_eval_depth_increment_in_test_profile() {
        const STACK_SIZE_BYTES: usize = 4 * 1024 * 1024;
        const DEPTH_LIMIT: usize = 128;

        let thread = std::thread::Builder::new()
            // The test-only override keeps this policy-measurement harness below its 4 MiB stack.
            .stack_size(STACK_SIZE_BYTES)
            .spawn(|| {
                reset_frame_diagnostics();
                set_eval_depth_limit_override(Some(DEPTH_LIMIT));
                start_stack_pointer_measurement();

                let expr = crate::parser::parse_expr("(rec f -> fun n -> 1 + f n) 0")
                    .expect("the non-tail recursion trip expression must parse");
                crate::typechecker::typecheck(&expr)
                    .expect("the non-tail recursion trip expression must typecheck");
                let evaluation = eval(&expr, &Environment::new());
                clear_eval_depth_limit_override();

                assert!(matches!(evaluation, Err(EvalError::RecursionLimit)));
                let (entry_stack_pointer, deepest_stack_pointer) = take_stack_pointer_measurement()
                    .expect("the guard probe must record entry and deepest stack pointers");
                let stack_delta = entry_stack_pointer.abs_diff(deepest_stack_pointer);
                let depth_increments = DEPTH_LIMIT - 1;
                let (eval_inner_entries, eval_app_entries, eval_with_tco_entries) =
                    frame_diagnostic_entry_counts();

                assert!(
                    stack_delta > 0,
                    "the evaluator must consume stack while recursing"
                );
                assert!(eval_inner_entries > 0);
                assert!(eval_app_entries > 0);
                assert!(eval_with_tco_entries > 0);
                eprintln!(
                    "debug/test stack measurement: {stack_delta} bytes across {depth_increments} \
                     depth increments ({} bytes/increment)",
                    stack_delta / depth_increments
                );
            })
            .expect("the measurement thread must spawn");

        thread
            .join()
            .expect("the measurement thread must not panic");
    }

    #[test]
    fn measures_eval_depth_increments_per_non_tail_recursion_level() {
        const LOWER_LOGICAL_DEPTH: i64 = 16;
        const UPPER_LOGICAL_DEPTH: i64 = 32;

        let lower_expr = crate::parser::parse_expr(&format!(
            "(rec f -> fun n -> if n == 0 then 0 else 1 + f (n - 1)) {LOWER_LOGICAL_DEPTH}"
        ))
        .expect("the lower-depth non-tail recursion expression must parse");
        let upper_expr = crate::parser::parse_expr(&format!(
            "(rec f -> fun n -> if n == 0 then 0 else 1 + f (n - 1)) {UPPER_LOGICAL_DEPTH}"
        ))
        .expect("the upper-depth non-tail recursion expression must parse");

        crate::typechecker::typecheck(&lower_expr)
            .expect("the lower-depth non-tail recursion expression must typecheck");
        crate::typechecker::typecheck(&upper_expr)
            .expect("the upper-depth non-tail recursion expression must typecheck");

        let _ = take_max_eval_depth();
        assert_eq!(
            eval(&lower_expr, &Environment::new()),
            Ok(Value::Int(LOWER_LOGICAL_DEPTH))
        );
        let lower_depth = take_max_eval_depth();

        assert_eq!(
            eval(&upper_expr, &Environment::new()),
            Ok(Value::Int(UPPER_LOGICAL_DEPTH))
        );
        let upper_depth = take_max_eval_depth();
        let additional_depth_increments = upper_depth
            .checked_sub(lower_depth)
            .expect("non-tail recursion must increase the recorded evaluator depth");
        let additional_logical_levels = UPPER_LOGICAL_DEPTH - LOWER_LOGICAL_DEPTH;

        assert!(additional_depth_increments > 0);
        eprintln!(
            "debug/test depth multiplier: {additional_depth_increments}/{additional_logical_levels} \
             depth increments per logical non-tail recursion level"
        );
    }

    #[test]
    fn tail_calls_do_not_accumulate_evaluator_depth() {
        const RAMP: [i64; 3] = [1_000, 10_000, 100_000];

        let thread = std::thread::Builder::new()
            .stack_size(EVALUATOR_STACK_SIZE)
            .spawn(|| {
                let mut observed_depths = Vec::with_capacity(RAMP.len());

                for depth in RAMP {
                    let expr = crate::parser::parse_expr(&format!(
                        "(rec f -> fun n -> if n == 0 then 0 else f (n - 1)) {depth}"
                    ))
                    .expect("the tail-recursive countdown must parse");
                    crate::typechecker::typecheck(&expr)
                        .expect("the tail-recursive countdown must typecheck");

                    let _ = take_max_eval_depth();
                    assert_eq!(eval(&expr, &Environment::new()), Ok(Value::Int(0)));
                    observed_depths.push(take_max_eval_depth());
                }

                eprintln!("tail forwarding depth ramp: {observed_depths:?}");
                observed_depths
            })
            .expect("the tail-forwarding test thread must spawn");

        let observed_depths = thread
            .join()
            .expect("the tail-forwarding test thread must not panic");
        // If this grows with the ramp, the expression is not tail-position under this evaluator
        // or the forwarding invariant is broken; stop and report rather than weakening the guard.
        assert!(
            observed_depths
                .windows(2)
                .all(|window| window[0] == window[1]),
            "tail calls must preserve a flat evaluator depth across the ramp"
        );
    }

    #[test]
    fn curried_rec_tail_call_stays_flat_for_small_ramp() {
        const LOWER: i64 = 16;
        const UPPER: i64 = 32;

        let thread = std::thread::Builder::new()
            .stack_size(EVALUATOR_STACK_SIZE)
            .spawn(|| {
                let mut depths = Vec::new();
                for loops in [LOWER, UPPER] {
                    let expr = crate::parser::parse_expr(&format!(
                        "(rec f -> fun acc -> fun n -> if n == 0 then acc else f (acc + n) (n - 1)) 0 {loops}"
                    ))
                    .expect("the curried recursive accumulator must parse");
                    crate::typechecker::typecheck(&expr)
                        .expect("the curried recursive accumulator must typecheck");
                    let _ = take_max_eval_depth();
                    assert_eq!(eval(&expr, &Environment::new()), Ok(Value::Int(loops * (loops + 1) / 2)));
                    depths.push(take_max_eval_depth());
                }
                eprintln!("curried tail-call depth ramp: {depths:?}");
                depths
            })
            .expect("the depth measurement thread must spawn");
        let depths = thread
            .join()
            .expect("the depth measurement thread must not panic");
        assert_eq!(depths[0], depths[1], "curried tail calls must remain flat");
    }

    #[test]
    fn peel_rec_params_binds_acc_first_for_two_arg_call() {
        let body =
            crate::parser::parse_expr("fun n -> if n == 0 then acc else f (acc + n) (n - 1)")
                .expect("the recursive body must parse");
        let (params, inner) = peel_rec_params("acc", &body, 2);
        assert_eq!(params, ["acc", "n"]);
        assert!(matches!(inner, Expr::If(_, _, _)));
    }

    #[test]
    fn curried_if_tail_rec_stays_flat_across_ramp() {
        const RAMP: [i64; 3] = [1_000, 10_000, 100_000];
        let thread = std::thread::Builder::new()
            .stack_size(EVALUATOR_STACK_SIZE)
            .spawn(|| {
                let mut depths = Vec::new();
                for loops in RAMP {
                    let expr = crate::parser::parse_expr(&format!(
                        "(rec f -> fun acc -> fun n -> if n == 0 then acc else f (acc + n) (n - 1)) 0 {loops}"
                    ))
                    .expect("the curried recursive accumulator must parse");
                    crate::typechecker::typecheck(&expr)
                        .expect("the curried recursive accumulator must typecheck");
                    let _ = take_max_eval_depth();
                    assert_eq!(
                        eval(&expr, &Environment::new()),
                        Ok(Value::Int(loops * (loops + 1) / 2))
                    );
                    depths.push(take_max_eval_depth());
                }
                eprintln!("curried if-tail depth ramp: {depths:?}");
                depths
            })
            .expect("the curried ramp thread must spawn");
        let depths = thread.join().expect("the curried ramp must not panic");
        assert!(depths.windows(2).all(|window| window[0] == window[1]));
    }

    #[test]
    fn curried_match_tail_rec_stays_flat_across_ramp() {
        const RAMP: [i64; 3] = [1_000, 10_000, 100_000];
        let thread = std::thread::Builder::new()
            .stack_size(EVALUATOR_STACK_SIZE)
            .spawn(|| {
                let mut depths = Vec::new();
                for loops in RAMP {
                    let expr = crate::parser::parse_expr(&format!(
                        "(rec f -> fun acc -> fun n -> match n with | 0 -> acc | _ -> f (acc + n) (n - 1)) 0 {loops}"
                    ))
                    .expect("the curried match-tail accumulator must parse");
                    crate::typechecker::typecheck(&expr)
                        .expect("the curried match-tail accumulator must typecheck");
                    let _ = take_max_eval_depth();
                    assert_eq!(
                        eval(&expr, &Environment::new()),
                        Ok(Value::Int(loops * (loops + 1) / 2))
                    );
                    let depth = take_max_eval_depth();
                    eprintln!("curried match-tail depth at {loops}: {depth}");
                    depths.push(depth);
                }
                depths
            })
            .expect("the curried match-tail ramp thread must spawn");
        let depths = thread
            .join()
            .expect("the curried match-tail ramp must not panic");
        assert!(
            depths.windows(2).all(|window| window[0] == window[1]),
            "curried match-tail calls must preserve a flat evaluator depth across the ramp"
        );
    }

    /// The value of `body` evaluated after the definitions of
    /// `examples/string.par`, in place of its trailing `0` body, linked
    /// through the implicit prelude the way the CLI links it.
    fn string_corpus(body: &str) -> Value {
        let library = include_str!("../examples/string.par");
        let definitions = library
            .trim_end()
            .strip_suffix('0')
            .expect("examples/string.par ends with its 0 body");
        let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let source = format!("{definitions}{body}");
        let linked = crate::pipeline::link_imports(&examples, None, &source)
            .expect("the string corpus must link")
            .expect("the string corpus must parse");
        eval_program(&linked.program, &Environment::new()).expect("the string corpus must evaluate")
    }

    #[test]
    fn corpus_match_tail_workload_stays_flat_across_ramp() {
        // The string corpus exercises `strrev`'s match-tail recursion. The measured flat depth is
        // 1 at the largest input; the guard limit is 2, leaving one increment of margin.
        const RAMP: [usize; 3] = [100, 200, 400];
        let thread = std::thread::Builder::new()
            .stack_size(EVALUATOR_STACK_SIZE)
            .spawn(|| {
                let strrev = string_corpus("strrev");

                let make_input = |length| {
                    let mut input = Value::variant("Nil", Vec::new());
                    for _ in 0..length {
                        input = Value::variant("Cons", vec![Value::Char('x'), input]);
                    }
                    input
                };
                let nil = Value::variant("Nil", Vec::new());

                let _ = take_max_eval_depth();
                let measurement = apply_value_spine(
                    strrev.clone(),
                    vec![nil.clone(), make_input(RAMP[RAMP.len() - 1])],
                    0,
                );
                assert!(matches!(
                    measurement,
                    Ok(Value::Variant(name, _)) if name == "Cons"
                ));
                let measured_flat_depth = take_max_eval_depth();
                let depth_limit = measured_flat_depth
                    .checked_add(1)
                    .expect("the measured corpus depth must leave room for the guard margin");
                eprintln!(
                    "corpus match-tail measured flat depth: {measured_flat_depth}; guard limit: {depth_limit}"
                );

                set_eval_depth_limit_override(Some(depth_limit));
                let mut observations = Vec::with_capacity(RAMP.len());
                for length in RAMP {
                    let _ = take_max_eval_depth();
                    let result = apply_value_spine(
                        strrev.clone(),
                        vec![nil.clone(), make_input(length)],
                        0,
                    );
                    observations.push((result, take_max_eval_depth()));
                }
                clear_eval_depth_limit_override();
                let mut depths = Vec::with_capacity(observations.len());
                for (result, depth) in observations {
                    assert!(matches!(
                        result,
                        Ok(Value::Variant(name, _)) if name == "Cons"
                    ));
                    depths.push(depth);
                }
                eprintln!("corpus match-tail depth ramp: {depths:?}");
                depths
            })
            .expect("the corpus match-tail measurement thread must spawn");
        let depths = thread
            .join()
            .expect("the corpus match-tail measurement thread must not panic");
        assert!(depths.windows(2).all(|window| window[0] == window[1]));
    }

    #[test]
    fn saturated_partial_curried_rec_stays_flat_across_ramp() {
        // Under-application returns a closure with `acc` and the recursive closure bound.
        // Saturation evaluates the residual body once, then the self-call resolves to the full
        // recursive closure and re-enters TCO; this setup prefix must remain constant.
        const RAMP: [i64; 3] = [1_000, 10_000, 100_000];
        let thread = std::thread::Builder::new()
            .stack_size(EVALUATOR_STACK_SIZE)
            .spawn(|| {
                let mut depths = Vec::new();
                for loops in RAMP {
                    let expr = crate::parser::parse_expr(&format!(
                        "let sum = rec f -> fun acc -> fun n -> if n == 0 then acc else f (acc + n) (n - 1) in let partial = sum 0 in partial {loops}"
                    ))
                    .expect("the saturated partial recursive accumulator must parse");
                    crate::typechecker::typecheck(&expr)
                        .expect("the saturated partial recursive accumulator must typecheck");
                    let _ = take_max_eval_depth();
                    assert_eq!(
                        eval(&expr, &Environment::new()),
                        Ok(Value::Int(loops * (loops + 1) / 2))
                    );
                    let depth = take_max_eval_depth();
                    eprintln!("saturated partial depth at {loops}: {depth}");
                    depths.push(depth);
                }
                depths
            })
            .expect("the saturated partial ramp thread must spawn");
        let depths = thread
            .join()
            .expect("the saturated partial ramp must not panic");
        assert!(
            depths.windows(2).all(|window| window[0] == window[1]),
            "saturating a partial recursive application must preserve a flat evaluator depth"
        );
    }

    #[test]
    fn corpus_strcat_constructor_wrap_grows_depth_linearly() {
        // `Cons c (cat rest s2)` is a Constructor, not an App. The TCO loop falls back to
        // `eval_inner`, and `eval_constructor` evaluates its recursive argument at `depth + 1`.
        // The observed cost is one depth increment per list element: 201 at 200 elements, safely
        // below DEFAULT_MAX_EVAL_DEPTH (4,000).
        const RAMP: [usize; 3] = [50, 100, 200];
        let thread = std::thread::Builder::new()
            .stack_size(EVALUATOR_STACK_SIZE)
            .spawn(|| {
                let strcat = string_corpus("strcat");
                let make_input = |length| {
                    let mut input = Value::variant("Nil", Vec::new());
                    for _ in 0..length {
                        input = Value::variant("Cons", vec![Value::Char('x'), input]);
                    }
                    input
                };
                let nil = Value::variant("Nil", Vec::new());
                let mut depths = Vec::new();
                for length in RAMP {
                    let _ = take_max_eval_depth();
                    let result =
                        apply_value_spine(strcat.clone(), vec![make_input(length), nil.clone()], 0);
                    assert!(matches!(
                        result,
                        Ok(Value::Variant(name, _)) if name == "Cons"
                    ));
                    let depth = take_max_eval_depth();
                    eprintln!("corpus strcat depth at {length}: {depth}");
                    depths.push(depth);
                }
                depths
            })
            .expect("the corpus strcat measurement thread must spawn");
        let depths = thread
            .join()
            .expect("the corpus strcat measurement thread must not panic");
        assert!(
            depths.windows(2).all(|window| window[0] < window[1]),
            "constructor-wrapped strcat recursion must increase evaluator depth"
        );
        let first_growth = depths[1] - depths[0];
        let second_growth = depths[2] - depths[1];
        assert_eq!(
            second_growth,
            first_growth * 2,
            "strcat depth must grow linearly with its input length"
        );
        assert!(
            depths[2] < DEFAULT_MAX_EVAL_DEPTH,
            "the largest strcat workload must retain depth-limit headroom"
        );
    }

    // Test Value Clone and PartialEq
    #[test]
    fn test_value_clone() {
        let val = Value::Int(42);
        let cloned = val.clone();
        assert_eq!(val, cloned);
    }

    #[test]
    fn test_value_equality() {
        assert_eq!(Value::Int(42), Value::Int(42));
        assert_ne!(Value::Int(42), Value::Int(43));
        assert_eq!(Value::Bool(true), Value::Bool(true));
        assert_ne!(Value::Bool(true), Value::Bool(false));
    }

    // Test complex scenarios
    #[test]
    fn test_eval_complex_nested() {
        let env = Environment::new();
        // let double = fun x -> x + x in double 21
        let expr = Expr::Let(
            "double".to_string(),
            None,
            Box::new(Expr::Fun(
                "x".to_string(),
                None,
                Box::new(Expr::BinOp(
                    BinOp::Add,
                    Box::new(Expr::Var("x".to_string())),
                    Box::new(Expr::Var("x".to_string())),
                )),
            )),
            Box::new(Expr::App(
                Box::new(Expr::Var("double".to_string())),
                Box::new(Expr::Int(21)),
            )),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_partial_application() {
        let env = Environment::new();
        // let add = fun x -> fun y -> x + y in let add5 = add 5 in add5 10
        let expr = Expr::Let(
            "add".to_string(),
            None,
            Box::new(Expr::Fun(
                "x".to_string(),
                None,
                Box::new(Expr::Fun(
                    "y".to_string(),
                    None,
                    Box::new(Expr::BinOp(
                        BinOp::Add,
                        Box::new(Expr::Var("x".to_string())),
                        Box::new(Expr::Var("y".to_string())),
                    )),
                )),
            )),
            Box::new(Expr::Let(
                "add5".to_string(),
                None,
                Box::new(Expr::App(
                    Box::new(Expr::Var("add".to_string())),
                    Box::new(Expr::Int(5)),
                )),
                Box::new(Expr::App(
                    Box::new(Expr::Var("add5".to_string())),
                    Box::new(Expr::Int(10)),
                )),
            )),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(15)));
    }

    #[test]
    fn test_eval_nested_if() {
        let env = Environment::new();
        // if true then (if false then 1 else 2) else 3
        let expr = Expr::If(
            Box::new(Expr::Bool(true)),
            Box::new(Expr::If(
                Box::new(Expr::Bool(false)),
                Box::new(Expr::Int(1)),
                Box::new(Expr::Int(2)),
            )),
            Box::new(Expr::Int(3)),
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(2)));
    }

    // Test environment merge
    #[test]
    fn test_environment_merge() {
        let mut env1 = Environment::new();
        env1.bind("x".to_string(), Value::Int(1));

        let mut env2 = Environment::new();
        env2.bind("y".to_string(), Value::Int(2));

        let merged = env1.merge(&env2);
        assert_eq!(merged.lookup("x"), Some(&Value::Int(1)));
        assert_eq!(merged.lookup("y"), Some(&Value::Int(2)));
    }

    #[test]
    fn test_environment_merge_shadowing() {
        let mut env1 = Environment::new();
        env1.bind("x".to_string(), Value::Int(1));

        let mut env2 = Environment::new();
        env2.bind("x".to_string(), Value::Int(2));

        let merged = env1.merge(&env2);
        // Later binding should shadow
        assert_eq!(merged.lookup("x"), Some(&Value::Int(2)));
    }

    // Test extract_bindings helper
    #[test]
    fn test_extract_bindings_single() {
        let expr = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(42)),
            Box::new(Expr::Int(0)),
        );
        let env = Environment::new();
        let result_env = extract_bindings(&expr, &env).unwrap();
        assert_eq!(result_env.lookup("x"), Some(&Value::Int(42)));
    }

    #[test]
    fn test_extract_bindings_nested() {
        let expr = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(1)),
            Box::new(Expr::Let(
                "y".to_string(),
                None,
                Box::new(Expr::Int(2)),
                Box::new(Expr::Int(0)),
            )),
        );
        let env = Environment::new();
        let result_env = extract_bindings(&expr, &env).unwrap();
        assert_eq!(result_env.lookup("x"), Some(&Value::Int(1)));
        assert_eq!(result_env.lookup("y"), Some(&Value::Int(2)));
    }

    #[test]
    fn test_extract_bindings_with_functions() {
        let expr = Expr::Let(
            "double".to_string(),
            None,
            Box::new(Expr::Fun(
                "x".to_string(),
                None,
                Box::new(Expr::BinOp(
                    BinOp::Mul,
                    Box::new(Expr::Var("x".to_string())),
                    Box::new(Expr::Int(2)),
                )),
            )),
            Box::new(Expr::Int(0)),
        );
        let env = Environment::new();
        let result_env = extract_bindings(&expr, &env).unwrap();
        assert!(matches!(
            result_env.lookup("double"),
            Some(Value::Closure(_, _, _))
        ));
    }

    #[test]
    fn test_eval_program_rejects_unresolved_import() {
        let env = Environment::new();
        let program = Program {
            decls: vec![Decl::Import(crate::ast::ImportDecl {
                path: "lib.par".to_string(),
                qualified: false,
                alias: None,
                items: crate::ast::ImportList::All,
            })],
            body: Some(Expr::Int(1)),
            ..Program::default()
        };
        assert_eq!(
            eval_program(&program, &env),
            Err(EvalError::UnresolvedImport(
                "unresolved import \"lib.par\": imports are linked by the module loader"
                    .to_string()
            ))
        );
    }

    // Test top-level program evaluation
    #[test]
    fn test_eval_program_single() {
        let env = Environment::new();
        let program = Program {
            decls: vec![Decl::Let {
                name: "x".to_string(),
                ty_ann: None,
                value: Expr::Int(42),
                doc: None,
            }],
            body: Some(Expr::Var("x".to_string())),
            ..Program::default()
        };
        assert_eq!(eval_program(&program, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_program_multiple() {
        let env = Environment::new();
        let program = Program {
            decls: vec![
                Decl::Let {
                    name: "x".to_string(),
                    ty_ann: None,
                    value: Expr::Int(10),
                    doc: None,
                },
                Decl::Let {
                    name: "y".to_string(),
                    ty_ann: None,
                    value: Expr::Int(32),
                    doc: None,
                },
            ],
            body: Some(Expr::BinOp(
                BinOp::Add,
                Box::new(Expr::Var("x".to_string())),
                Box::new(Expr::Var("y".to_string())),
            )),
            ..Program::default()
        };
        assert_eq!(eval_program(&program, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_program_with_functions() {
        let env = Environment::new();
        let program = Program {
            decls: vec![Decl::Let {
                name: "double".to_string(),
                ty_ann: None,
                value: Expr::Fun(
                    "x".to_string(),
                    None,
                    Box::new(Expr::BinOp(
                        BinOp::Mul,
                        Box::new(Expr::Var("x".to_string())),
                        Box::new(Expr::Int(2)),
                    )),
                ),
                doc: None,
            }],
            body: Some(Expr::App(
                Box::new(Expr::Var("double".to_string())),
                Box::new(Expr::Int(21)),
            )),
            ..Program::default()
        };
        assert_eq!(eval_program(&program, &env), Ok(Value::Int(42)));
    }

    #[test]
    fn test_eval_program_scoping() {
        let env = Environment::new();
        // let x = 10; let y = x + 5; y
        let program = Program {
            decls: vec![
                Decl::Let {
                    name: "x".to_string(),
                    ty_ann: None,
                    value: Expr::Int(10),
                    doc: None,
                },
                Decl::Let {
                    name: "y".to_string(),
                    ty_ann: None,
                    value: Expr::BinOp(
                        BinOp::Add,
                        Box::new(Expr::Var("x".to_string())),
                        Box::new(Expr::Int(5)),
                    ),
                    doc: None,
                },
            ],
            body: Some(Expr::Var("y".to_string())),
            ..Program::default()
        };
        assert_eq!(eval_program(&program, &env), Ok(Value::Int(15)));
    }

    #[test]
    fn extend_shares_the_parent_frame() {
        let base = Environment::new().extend("x".to_string(), Value::Int(1));
        let child = base.extend("y".to_string(), Value::Int(2));
        let parent = child.frame.parent.as_ref().expect("extend sets a parent");
        assert!(Rc::ptr_eq(&parent.frame, &base.frame));
        assert_eq!(child.lookup("x"), Some(&Value::Int(1)));
        assert_eq!(child.lookup("y"), Some(&Value::Int(2)));
    }

    #[test]
    fn bind_on_a_shared_environment_copies_on_write() {
        let original = Environment::new().extend("x".to_string(), Value::Int(1));
        let mut copy = original.clone();
        copy.bind("x".to_string(), Value::Int(2));
        assert_eq!(original.lookup("x"), Some(&Value::Int(1)));
        assert_eq!(copy.lookup("x"), Some(&Value::Int(2)));
        assert!(!Rc::ptr_eq(&original.frame, &copy.frame));
    }

    #[test]
    fn merge_prefers_parent_then_fallback_and_shares_both() {
        let own = Environment::new()
            .extend("a".to_string(), Value::Int(1))
            .extend("b".to_string(), Value::Int(2));
        let other = Environment::new().extend("a".to_string(), Value::Int(10));
        let merged = own.merge(&other);
        assert_eq!(merged.lookup("a"), Some(&Value::Int(10)));
        assert_eq!(merged.lookup("b"), Some(&Value::Int(2)));
        let parent = merged.frame.parent.as_ref().expect("merge sets a parent");
        let fallback = merged
            .frame
            .fallback
            .as_ref()
            .expect("merge sets a fallback");
        assert!(Rc::ptr_eq(&parent.frame, &other.frame));
        assert!(Rc::ptr_eq(&fallback.frame, &own.frame));
    }

    /// Runs `work` on a fresh thread with a 1 MiB stack, far too small for a
    /// recursive drop of a million-deep value.
    fn drop_on_small_stack(work: fn()) {
        std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(work)
            .expect("the small-stack thread spawns")
            .join()
            .expect("the small-stack thread finishes");
    }

    #[test]
    fn dropping_a_long_variant_chain_is_iterative() {
        drop_on_small_stack(|| {
            let mut list = Value::variant("Nil", Vec::new());
            for _ in 0..1_000_000 {
                list = Value::variant("Cons", vec![Value::Int(1), list]);
            }
            drop(list);
        });
    }

    #[test]
    fn dropping_a_long_tuple_nesting_is_iterative() {
        drop_on_small_stack(|| {
            let mut nested = Value::tuple(Vec::new());
            for _ in 0..1_000_000 {
                nested = Value::tuple(vec![nested, Value::Int(0)]);
            }
            drop(nested);
        });
    }

    #[test]
    fn dropping_a_long_record_nesting_is_iterative() {
        drop_on_small_stack(|| {
            let mut nested = Value::record(Vec::new());
            for _ in 0..1_000_000 {
                nested = Value::record(vec![("next".to_string(), nested)]);
            }
            drop(nested);
        });
    }

    #[test]
    fn dropping_a_long_environment_chain_is_iterative() {
        drop_on_small_stack(|| {
            let mut env = Environment::new();
            for index in 0..1_000_000_i64 {
                env = env.extend("x".to_string(), Value::Int(index));
            }
            drop(env);
        });
    }

    #[test]
    fn dropping_a_long_closure_chain_is_iterative() {
        drop_on_small_stack(|| {
            let mut closure = Value::Int(0);
            for _ in 0..1_000_000 {
                let captured = Environment::new().extend("f".to_string(), closure);
                closure = Value::Closure("x".to_string(), Rc::new(Expr::Int(0)), captured);
            }
            drop(closure);
        });
    }

    #[test]
    fn dropping_a_value_keeps_a_shared_tail_intact() {
        let nil = Value::variant("Nil", Vec::new());
        let tail = Value::variant("Cons", vec![Value::Int(2), nil.clone()]);
        let list = Value::variant("Cons", vec![Value::Int(1), tail.clone()]);
        drop(list);
        assert_eq!(tail, Value::variant("Cons", vec![Value::Int(2), nil]));
        assert_eq!(
            format!("{tail:?}"),
            "Variant(\"Cons\", [Int(2), Variant(\"Nil\", [])])"
        );
    }

    #[test]
    fn test_extend_env_with_program() {
        let program = Program {
            decls: vec![
                Decl::Let {
                    name: "x".to_string(),
                    ty_ann: None,
                    value: Expr::Int(1),
                    doc: None,
                },
                Decl::Let {
                    name: "y".to_string(),
                    ty_ann: None,
                    value: Expr::Int(2),
                    doc: None,
                },
            ],
            body: Some(Expr::Int(0)),
            ..Program::default()
        };
        let env = Environment::new();
        let result_env = extend_env_with_program(&program, &env).unwrap();
        assert_eq!(result_env.lookup("x"), Some(&Value::Int(1)));
        assert_eq!(result_env.lookup("y"), Some(&Value::Int(2)));
    }

    // Test Tuple evaluation
    #[test]
    fn test_eval_tuple_simple() {
        let env = Environment::new();
        let expr = Expr::Tuple(vec![Expr::Int(1), Expr::Int(2), Expr::Int(3)]);
        assert_eq!(
            eval(&expr, &env),
            Ok(Value::tuple(vec![
                Value::Int(1),
                Value::Int(2),
                Value::Int(3)
            ]))
        );
    }

    #[test]
    fn test_eval_tuple_empty() {
        let env = Environment::new();
        let expr = Expr::Tuple(vec![]);
        assert_eq!(eval(&expr, &env), Ok(Value::tuple(vec![])));
    }

    #[test]
    fn test_eval_tuple_mixed() {
        let env = Environment::new();
        let expr = Expr::Tuple(vec![Expr::Int(42), Expr::Bool(true)]);
        assert_eq!(
            eval(&expr, &env),
            Ok(Value::tuple(vec![Value::Int(42), Value::Bool(true)]))
        );
    }

    #[test]
    fn test_eval_tuple_nested() {
        let env = Environment::new();
        let expr = Expr::Tuple(vec![
            Expr::Tuple(vec![Expr::Int(1), Expr::Int(2)]),
            Expr::Int(3),
        ]);
        assert_eq!(
            eval(&expr, &env),
            Ok(Value::tuple(vec![
                Value::tuple(vec![Value::Int(1), Value::Int(2)]),
                Value::Int(3)
            ]))
        );
    }

    #[test]
    fn test_eval_tuple_with_var() {
        let mut env = Environment::new();
        env.bind("x".to_string(), Value::Int(10));
        let expr = Expr::Tuple(vec![Expr::Var("x".to_string()), Expr::Int(20)]);
        assert_eq!(
            eval(&expr, &env),
            Ok(Value::tuple(vec![Value::Int(10), Value::Int(20)]))
        );
    }

    // Test TupleProj evaluation
    #[test]
    fn test_eval_tuple_proj_first() {
        let env = Environment::new();
        let expr = Expr::TupleProj(Box::new(Expr::Tuple(vec![Expr::Int(10), Expr::Int(20)])), 0);
        assert_eq!(eval(&expr, &env), Ok(Value::Int(10)));
    }

    #[test]
    fn test_eval_tuple_proj_second() {
        let env = Environment::new();
        let expr = Expr::TupleProj(Box::new(Expr::Tuple(vec![Expr::Int(10), Expr::Int(20)])), 1);
        assert_eq!(eval(&expr, &env), Ok(Value::Int(20)));
    }

    #[test]
    fn test_eval_tuple_proj_nested() {
        let env = Environment::new();
        // ((1, 2), (3, 4)).0.1 => 2
        let expr = Expr::TupleProj(
            Box::new(Expr::TupleProj(
                Box::new(Expr::Tuple(vec![
                    Expr::Tuple(vec![Expr::Int(1), Expr::Int(2)]),
                    Expr::Tuple(vec![Expr::Int(3), Expr::Int(4)]),
                ])),
                0,
            )),
            1,
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(2)));
    }

    #[test]
    fn test_eval_tuple_proj_out_of_bounds() {
        let env = Environment::new();
        let expr = Expr::TupleProj(Box::new(Expr::Tuple(vec![Expr::Int(10), Expr::Int(20)])), 2);
        assert!(matches!(
            eval(&expr, &env),
            Err(EvalError::IndexOutOfBounds(_))
        ));
    }

    #[test]
    fn test_eval_tuple_proj_non_tuple() {
        let env = Environment::new();
        let expr = Expr::TupleProj(Box::new(Expr::Int(42)), 0);
        assert!(matches!(eval(&expr, &env), Err(EvalError::TypeError(_))));
    }

    // Test pattern matching with tuples
    #[test]
    fn test_match_pattern_tuple_simple() {
        let env = Environment::new();
        let pattern = Pattern::Tuple(vec![
            Pattern::Var("x".to_string()),
            Pattern::Var("y".to_string()),
        ]);
        let value = Value::tuple(vec![Value::Int(1), Value::Int(2)]);
        let result = match_pattern(&pattern, &value, &env);
        assert!(result.is_some());
        let new_env = result.unwrap();
        assert_eq!(new_env.lookup("x"), Some(&Value::Int(1)));
        assert_eq!(new_env.lookup("y"), Some(&Value::Int(2)));
    }

    #[test]
    fn test_match_pattern_tuple_with_literal() {
        let env = Environment::new();
        let pattern = Pattern::Tuple(vec![
            Pattern::Literal(Literal::Int(0)),
            Pattern::Var("y".to_string()),
        ]);
        let value = Value::tuple(vec![Value::Int(0), Value::Int(5)]);
        let result = match_pattern(&pattern, &value, &env);
        assert!(result.is_some());
        let new_env = result.unwrap();
        assert_eq!(new_env.lookup("y"), Some(&Value::Int(5)));
    }

    #[test]
    fn test_match_pattern_tuple_mismatch() {
        let env = Environment::new();
        let pattern = Pattern::Tuple(vec![
            Pattern::Literal(Literal::Int(0)),
            Pattern::Var("y".to_string()),
        ]);
        let value = Value::tuple(vec![Value::Int(1), Value::Int(5)]);
        let result = match_pattern(&pattern, &value, &env);
        assert!(result.is_none());
    }

    #[test]
    fn test_match_pattern_tuple_wrong_length() {
        let env = Environment::new();
        let pattern = Pattern::Tuple(vec![Pattern::Var("x".to_string())]);
        let value = Value::tuple(vec![Value::Int(1), Value::Int(2)]);
        let result = match_pattern(&pattern, &value, &env);
        assert!(result.is_none());
    }

    #[test]
    fn test_match_pattern_tuple_nested() {
        let env = Environment::new();
        let pattern = Pattern::Tuple(vec![
            Pattern::Tuple(vec![
                Pattern::Var("a".to_string()),
                Pattern::Var("b".to_string()),
            ]),
            Pattern::Var("c".to_string()),
        ]);
        let value = Value::tuple(vec![
            Value::tuple(vec![Value::Int(1), Value::Int(2)]),
            Value::Int(3),
        ]);
        let result = match_pattern(&pattern, &value, &env);
        assert!(result.is_some());
        let new_env = result.unwrap();
        assert_eq!(new_env.lookup("a"), Some(&Value::Int(1)));
        assert_eq!(new_env.lookup("b"), Some(&Value::Int(2)));
        assert_eq!(new_env.lookup("c"), Some(&Value::Int(3)));
    }

    #[test]
    fn test_eval_match_with_tuple() {
        let env = Environment::new();
        // match (10, 20) with | (0, 0) -> 0 | (x, y) -> x + y
        let expr = Expr::Match(
            Box::new(Expr::Tuple(vec![Expr::Int(10), Expr::Int(20)])),
            vec![
                (
                    Pattern::Tuple(vec![
                        Pattern::Literal(Literal::Int(0)),
                        Pattern::Literal(Literal::Int(0)),
                    ]),
                    Expr::Int(0),
                ),
                (
                    Pattern::Tuple(vec![
                        Pattern::Var("x".to_string()),
                        Pattern::Var("y".to_string()),
                    ]),
                    Expr::BinOp(
                        BinOp::Add,
                        Box::new(Expr::Var("x".to_string())),
                        Box::new(Expr::Var("y".to_string())),
                    ),
                ),
            ],
        );
        assert_eq!(eval(&expr, &env), Ok(Value::Int(30)));
    }

    // Test Value Display
    #[test]
    fn test_value_display_tuple() {
        let val = Value::tuple(vec![Value::Int(1), Value::Int(2), Value::Int(3)]);
        assert_eq!(format!("{val}"), "(1, 2, 3)");
    }

    #[test]
    fn test_value_display_tuple_empty() {
        let val = Value::tuple(vec![]);
        assert_eq!(format!("{val}"), "()");
    }

    #[test]
    fn test_value_display_tuple_nested() {
        let val = Value::tuple(vec![
            Value::tuple(vec![Value::Int(1), Value::Int(2)]),
            Value::Int(3),
        ]);
        assert_eq!(format!("{val}"), "((1, 2), 3)");
    }

    /// Under-applying a `rec` closure returns a `Value::PeeledClosure` that
    /// shares the recursive body instead of copying the residual body.
    #[test]
    fn rec_partial_application_shares_rec_body() -> Result<(), String> {
        let expr = crate::parser::parse_expr(
            "let sum = rec f -> fun acc -> fun n -> (if n == 0 then acc else f (acc + n) (n - 1)) in (sum 0, sum 1)",
        )?;
        let value = eval(&expr, &Environment::new()).map_err(|err| err.to_string())?;
        let Value::Tuple(fields) = &value else {
            return Err(format!("expected a tuple, got {value}"));
        };
        assert!(matches!(
            (&fields[0], &fields[1]),
            (Value::PeeledClosure(_, left, 1, _), Value::PeeledClosure(_, right, 1, _))
                if Rc::ptr_eq(left, right)
        ));
        assert_eq!(fields[0].to_string(), "<function n>");
        Ok(())
    }

    /// Applying a curried non-recursive function to fewer arguments than it
    /// has parameters returns a `Value::PeeledClosure` that shares the body
    /// of the outermost closure.
    #[test]
    fn curried_partial_application_shares_function_body() -> Result<(), String> {
        let expr = crate::parser::parse_expr(
            "let add = fun a -> fun b -> fun c -> a + b + c in (add 1 2, add 3 4)",
        )?;
        let value = eval(&expr, &Environment::new()).map_err(|err| err.to_string())?;
        let Value::Tuple(fields) = &value else {
            return Err(format!("expected a tuple, got {value}"));
        };
        assert!(matches!(
            (&fields[0], &fields[1]),
            (Value::PeeledClosure(_, left, 2, _), Value::PeeledClosure(_, right, 2, _))
                if Rc::ptr_eq(left, right)
        ));
        assert_eq!(fields[0].to_string(), "<function c>");
        Ok(())
    }

    /// Fully applying shared `Value::PeeledClosure` values still computes
    /// the right results, one argument at a time or all at once.
    #[test]
    fn peeled_closures_apply_to_completion() -> Result<(), String> {
        let curried = crate::parser::parse_expr(
            "let add = fun a -> fun b -> fun c -> a + b + c in add 1 2 3",
        )?;
        assert_eq!(eval(&curried, &Environment::new()), Ok(Value::Int(6)));
        let staged = crate::parser::parse_expr(
            "let add = fun a -> fun b -> fun c -> a + b + c in let step = add 1 in let last = step 2 in last 3",
        )?;
        assert_eq!(eval(&staged, &Environment::new()), Ok(Value::Int(6)));
        let partial = crate::parser::parse_expr(
            "let sum = rec f -> fun acc -> fun n -> (if n == 0 then acc else f (acc + n) (n - 1)) in let partial = sum 0 in partial 10",
        )?;
        assert_eq!(eval(&partial, &Environment::new()), Ok(Value::Int(55)));
        Ok(())
    }
}
