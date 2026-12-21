//! A CEK abstract machine for strict Core evaluation.

use crate::eval::{ClosureData, Environment, EvalError, RecClosureData, Value};
use crate::term::{Alt, Lit, Term};
use std::rc::Rc;

/// The current term being evaluated or value being returned.
#[derive(Debug, Clone)]
pub enum Control {
    /// Evaluate a Core term. The term is shared with the program or closure
    /// it came from, so entering it never copies it.
    Eval(Rc<Term>),
    /// Return a computed value to the continuation.
    Return(Value),
}

/// A defunctionalized continuation frame.
#[derive(Debug, Clone)]
pub enum Frame {
    /// Evaluate an application argument after its function.
    AppArg(Rc<Term>, Environment),
    /// Apply a function value to the returned argument.
    AppCall(Value),
    /// Bind a `let` value before evaluating its body.
    LetBody(String, Rc<Term>, Environment),
    /// Select a conditional branch after evaluating its condition.
    IfBranch(Rc<Term>, Rc<Term>, Environment),
    /// Accumulate primitive arguments left to right: the operator, the
    /// values so far, the shared argument terms, and the index of the next
    /// argument to evaluate.
    PrimArgs(String, Vec<Value>, Rc<[Term]>, usize, Environment),
    /// Accumulate constructor arguments left to right: the constructor name,
    /// the values so far, the shared argument terms, and the index of the
    /// next argument to evaluate.
    ConArgs(String, Vec<Value>, Rc<[Term]>, usize, Environment),
    /// Select an alternative after evaluating a case scrutinee.
    CaseAlts(Rc<[Alt]>, Environment),
}

/// A complete CEK machine state.
#[derive(Debug, Clone)]
pub struct State {
    /// The current control component.
    pub control: Control,
    /// The current environment component.
    pub env: Environment,
    /// The continuation stack.
    pub kont: Vec<Frame>,
}

impl State {
    fn new(term: &Term, env: &Environment) -> Self {
        Self {
            control: Control::Eval(Rc::new(term.clone())),
            env: env.clone(),
            kont: Vec::new(),
        }
    }
}

/// The semantic kind of one machine transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    /// Resolve a variable from the environment.
    Lookup,
    /// Construct a runtime value.
    Construct,
    /// Push a continuation frame.
    Push,
    /// Apply a non-recursive closure.
    Beta,
    /// Apply a recursive closure and rebind its name.
    Unfold,
    /// Apply a primitive operation.
    Delta,
    /// Select a conditional branch.
    Branch,
    /// Select a case alternative and bind its fields.
    CaseSelect,
    /// Enter a `let` or `letrec` body.
    LetBind,
    /// Erase a type abstraction or application.
    Erase,
    /// Record the machine's completed state in a trace.
    Halt,
}

impl std::fmt::Display for StepKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Lookup => "lookup",
            Self::Construct => "construct",
            Self::Push => "push",
            Self::Beta => "beta",
            Self::Unfold => "unfold",
            Self::Delta => "delta",
            Self::Branch => "branch",
            Self::CaseSelect => "caseselect",
            Self::LetBind => "letbind",
            Self::Erase => "erase",
            Self::Halt => "halt",
        };
        write!(formatter, "{name}")
    }
}

impl std::fmt::Display for Control {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Eval(term) => write!(formatter, "eval {term}"),
            Self::Return(value) => write!(formatter, "return {value}"),
        }
    }
}

impl std::fmt::Display for Frame {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AppArg(argument, _) => write!(formatter, "AppArg({argument})"),
            Self::AppCall(value) => write!(formatter, "AppCall({value})"),
            Self::LetBody(name, body, _) => write!(formatter, "LetBody({name}, {body})"),
            Self::IfBranch(then_term, else_term, _) => {
                write!(formatter, "IfBranch({then_term}, {else_term})")
            }
            Self::PrimArgs(op, done, args, next, _) => write!(
                formatter,
                "PrimArgs({op}, [{}], [{}])",
                join_values(done),
                join_terms(pending_terms(args, *next))
            ),
            Self::ConArgs(name, done, args, next, _) => write!(
                formatter,
                "ConArgs({name}, [{}], [{}])",
                join_values(done),
                join_terms(pending_terms(args, *next))
            ),
            Self::CaseAlts(alts, _) => write!(formatter, "CaseAlts({} alts)", alts.len()),
        }
    }
}

impl std::fmt::Display for State {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let frames = self
            .kont
            .iter()
            .rev()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        write!(formatter, "<{} | kont: [{frames}]>", self.control)
    }
}

fn join_values(values: &[Value]) -> String {
    values
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn join_terms(terms: &[Term]) -> String {
    terms
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The argument terms of a `PrimArgs` or `ConArgs` frame that are still
/// pending: those from index `next` on (empty past the end).
pub(crate) fn pending_terms(args: &[Term], next: usize) -> &[Term] {
    args.get(next..).unwrap_or_default()
}

/// The result of one machine transition.
#[derive(Debug, Clone)]
pub enum StepOutcome {
    /// The machine made a transition and can continue.
    Continue(StepKind),
    /// The machine completed with a value.
    Done(Value),
}

impl StepKind {
    /// Returns `true` when this kind is a textbook reduction.
    #[must_use]
    pub fn is_reduction(self) -> bool {
        matches!(
            self,
            StepKind::Beta
                | StepKind::Unfold
                | StepKind::Delta
                | StepKind::Branch
                | StepKind::CaseSelect
                | StepKind::LetBind
                | StepKind::Erase
        )
    }
}

/// A state snapshot and the transition that follows it.
#[derive(Clone, Debug)]
pub struct TraceStep {
    /// The kind of transition represented by this snapshot.
    pub kind: StepKind,
    /// The machine state before the transition, or the final halted state.
    pub state: State,
}

impl TraceStep {
    /// Returns `true` when this trace step is a textbook reduction.
    #[must_use]
    pub fn is_reduction(&self) -> bool {
        self.kind.is_reduction()
    }
}

/// A mutable CEK machine.
#[derive(Debug, Clone)]
pub struct Machine {
    state: State,
}

impl Machine {
    /// Creates a machine that evaluates `term` under `env`.
    #[must_use]
    pub fn new(term: &Term, env: &Environment) -> Self {
        Self {
            state: State::new(term, env),
        }
    }

    /// Returns the current machine state.
    #[must_use]
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Advances the machine by one transition.
    ///
    /// The control component is moved out of the state rather than cloned.
    /// After [`StepOutcome::Done`] the state is unchanged (control stays
    /// `Return` of the result and the continuation is empty), so stepping
    /// again yields `Done` again.
    ///
    /// # Errors
    /// Returns an [`EvalError`] when the current transition is invalid. After
    /// an error the machine state is unspecified and must not be inspected
    /// or stepped further.
    pub fn step(&mut self) -> Result<StepOutcome, EvalError> {
        let control = std::mem::replace(&mut self.state.control, Control::Return(Value::Unit));
        match control {
            Control::Eval(term) => self.step_eval(&term),
            Control::Return(value) => self.step_return(value),
        }
    }

    /// Steps an `Eval` control. The term is borrowed: each transition keeps
    /// only reference-counted handles to the children it needs.
    fn step_eval(&mut self, term: &Term) -> Result<StepOutcome, EvalError> {
        match term {
            Term::Var(name) => self.eval_var(name),
            Term::Lit(literal) => {
                self.state.control = Control::Return(value_from_lit(literal));
                Ok(StepOutcome::Continue(StepKind::Construct))
            }
            Term::Lam(param, param_ty, body) => Ok(self.eval_lam(param, param_ty, body)),
            Term::App(function, argument) => Ok(self.eval_app(function, argument)),
            Term::Let(name, value, body) => Ok(self.eval_let(name, value, body)),
            Term::LetRec(name, ann, value, body) => self.eval_letrec(name, ann, value, body),
            Term::Con(name, _ty_args, args) => self.eval_con(name, args),
            Term::TyLam(_, _, inner) | Term::TyApp(inner, _) => Ok(self.eval_erased(inner)),
            Term::Case(scrutinee, alts) => Ok(self.eval_case(scrutinee, alts)),
        }
    }

    fn step_return(&mut self, value: Value) -> Result<StepOutcome, EvalError> {
        let Some(frame) = self.state.kont.pop() else {
            // Keep the halted state observable: control stays `Return(value)`.
            self.state.control = Control::Return(value.clone());
            return Ok(StepOutcome::Done(value));
        };
        match frame {
            Frame::AppArg(argument, env) => Ok(self.return_app_arg(value, argument, env)),
            Frame::AppCall(callee) => self.return_app_call(value, callee),
            Frame::LetBody(name, body, env) => Ok(self.return_let(value, &name, body, &env)),
            Frame::IfBranch(then_term, else_term, env) => {
                self.return_if(value, then_term, else_term, env)
            }
            Frame::PrimArgs(op, done, args, next, env) => {
                self.return_prim(value, op, done, args, next, env)
            }
            Frame::ConArgs(name, done, args, next, env) => {
                Ok(self.return_con(value, name, done, args, next, env))
            }
            Frame::CaseAlts(alts, env) => self.return_case(value, &alts, env),
        }
    }

    fn eval_var(&mut self, name: &str) -> Result<StepOutcome, EvalError> {
        let value = self
            .state
            .env
            .lookup(name)
            .cloned()
            .ok_or_else(|| EvalError::UnboundVar(name.to_string()))?;
        self.state.control = Control::Return(value);
        Ok(StepOutcome::Continue(StepKind::Lookup))
    }

    /// Builds a closure that shares `body` with its `Lam` term.
    fn eval_lam(
        &mut self,
        param: &str,
        param_ty: &crate::ty::Type,
        body: &Rc<Term>,
    ) -> StepOutcome {
        self.state.control = Control::Return(Value::Closure(Rc::new(ClosureData {
            param: param.to_string(),
            param_ty: param_ty.clone(),
            body: Rc::clone(body),
            env: self.state.env.clone(),
        })));
        StepOutcome::Continue(StepKind::Construct)
    }

    fn eval_app(&mut self, function: &Rc<Term>, argument: &Rc<Term>) -> StepOutcome {
        self.state
            .kont
            .push(Frame::AppArg(Rc::clone(argument), self.state.env.clone()));
        self.state.control = Control::Eval(Rc::clone(function));
        StepOutcome::Continue(StepKind::Push)
    }

    fn eval_let(&mut self, name: &str, value: &Rc<Term>, body: &Rc<Term>) -> StepOutcome {
        self.state.kont.push(Frame::LetBody(
            name.to_string(),
            Rc::clone(body),
            self.state.env.clone(),
        ));
        self.state.control = Control::Eval(Rc::clone(value));
        StepOutcome::Continue(StepKind::Push)
    }

    /// Binds `name` to a recursive closure that shares the body of the `Lam`
    /// value, then evaluates `body`.
    fn eval_letrec(
        &mut self,
        name: &str,
        ann: &crate::ty::Type,
        value: &Term,
        body: &Rc<Term>,
    ) -> Result<StepOutcome, EvalError> {
        let Term::Lam(param, param_ty, lambda_body) = value else {
            return Err(EvalError::TypeMismatch {
                expected: "lambda".to_string(),
                found: "non-lambda".to_string(),
            });
        };
        let rec = Value::RecClosure(Rc::new(RecClosureData {
            name: name.to_string(),
            param: param.clone(),
            param_ty: param_ty.clone(),
            ann: ann.clone(),
            body: Rc::clone(lambda_body),
            env: self.state.env.clone(),
        }));
        self.state.env = self.state.env.extend(name, rec);
        self.state.control = Control::Eval(Rc::clone(body));
        Ok(StepOutcome::Continue(StepKind::LetBind))
    }

    /// Dispatches a `Con` node by name. The argument terms stay in their
    /// shared slice: a frame keeps a handle to it and the next index.
    fn eval_con(&mut self, name: &str, args: &Rc<[Term]>) -> Result<StepOutcome, EvalError> {
        match name {
            "if" => self.eval_if(args),
            "+" | "-" | "*" | "/" | "<" | "eq" | "$show_len" | "$show_at" | "$show_string" => {
                self.eval_prim(name, args)
            }
            _ => Ok(self.eval_constructor(name, args)),
        }
    }

    /// Evaluates the condition of `if`; the frame holds both branches.
    fn eval_if(&mut self, args: &[Term]) -> Result<StepOutcome, EvalError> {
        let [condition, then_term, else_term] = args else {
            return Err(arity_error(3, args.len()));
        };
        let then_branch = Rc::new(then_term.clone());
        let else_branch = Rc::new(else_term.clone());
        self.state.kont.push(Frame::IfBranch(
            then_branch,
            else_branch,
            self.state.env.clone(),
        ));
        self.state.control = Control::Eval(Rc::new(condition.clone()));
        Ok(StepOutcome::Continue(StepKind::Push))
    }

    /// Evaluates the first operand of a primitive; the frame keeps the
    /// shared operands and the index of the next one.
    fn eval_prim(&mut self, op: &str, args: &Rc<[Term]>) -> Result<StepOutcome, EvalError> {
        let expected = prim_arity(op);
        if args.len() != expected {
            return Err(arity_error(expected, args.len()));
        }
        let Some(operand) = args.first() else {
            return Err(arity_error(expected, 0));
        };
        self.state.control = Control::Eval(Rc::new(operand.clone()));
        self.state.kont.push(Frame::PrimArgs(
            op.to_string(),
            Vec::with_capacity(expected),
            Rc::clone(args),
            1,
            self.state.env.clone(),
        ));
        Ok(StepOutcome::Continue(StepKind::Push))
    }

    /// Evaluates the first field of a constructor; the frame keeps the
    /// shared fields and the index of the next one.
    fn eval_constructor(&mut self, name: &str, args: &Rc<[Term]>) -> StepOutcome {
        let Some(field) = args.first() else {
            self.state.control = Control::Return(Value::con(name, Vec::new()));
            return StepOutcome::Continue(StepKind::Construct);
        };
        self.state.control = Control::Eval(Rc::new(field.clone()));
        self.state.kont.push(Frame::ConArgs(
            name.to_string(),
            Vec::with_capacity(args.len()),
            Rc::clone(args),
            1,
            self.state.env.clone(),
        ));
        StepOutcome::Continue(StepKind::Push)
    }

    fn eval_erased(&mut self, inner: &Rc<Term>) -> StepOutcome {
        self.state.control = Control::Eval(Rc::clone(inner));
        StepOutcome::Continue(StepKind::Erase)
    }

    fn eval_case(&mut self, scrutinee: &Rc<Term>, alts: &Rc<[Alt]>) -> StepOutcome {
        self.state
            .kont
            .push(Frame::CaseAlts(Rc::clone(alts), self.state.env.clone()));
        self.state.control = Control::Eval(Rc::clone(scrutinee));
        StepOutcome::Continue(StepKind::Push)
    }

    fn return_app_arg(
        &mut self,
        value: Value,
        argument: Rc<Term>,
        env: Environment,
    ) -> StepOutcome {
        self.state.kont.push(Frame::AppCall(value));
        self.state.env = env;
        self.state.control = Control::Eval(argument);
        StepOutcome::Continue(StepKind::Push)
    }

    fn return_app_call(&mut self, value: Value, callee: Value) -> Result<StepOutcome, EvalError> {
        match callee {
            Value::Closure(closure) => Ok(self.apply_closure(value, &closure)),
            Value::RecClosure(closure) => Ok(self.apply_rec_closure(value, &closure)),
            _ => Err(EvalError::NotAFunction),
        }
    }

    /// Enters the body of `closure`, which it shares with its `Lam` term:
    /// O(1) in the size of the body.
    fn apply_closure(&mut self, value: Value, closure: &ClosureData) -> StepOutcome {
        self.state.env = closure.env.extend(&closure.param, value);
        self.state.control = Control::Eval(Rc::clone(&closure.body));
        StepOutcome::Continue(StepKind::Beta)
    }

    /// Re-binds the recursive name and enters the shared body of `closure`:
    /// O(1) in the size of the body.
    fn apply_rec_closure(&mut self, value: Value, closure: &Rc<RecClosureData>) -> StepOutcome {
        let recursive = Value::RecClosure(Rc::clone(closure));
        self.state.env = closure
            .env
            .extend(&closure.name, recursive)
            .extend(&closure.param, value);
        self.state.control = Control::Eval(Rc::clone(&closure.body));
        StepOutcome::Continue(StepKind::Unfold)
    }

    fn return_let(
        &mut self,
        value: Value,
        name: &str,
        body: Rc<Term>,
        env: &Environment,
    ) -> StepOutcome {
        self.state.env = env.extend(name, value);
        self.state.control = Control::Eval(body);
        StepOutcome::Continue(StepKind::LetBind)
    }

    fn return_if(
        &mut self,
        value: Value,
        then_term: Rc<Term>,
        else_term: Rc<Term>,
        env: Environment,
    ) -> Result<StepOutcome, EvalError> {
        let branch = match value {
            Value::Bool(true) => then_term,
            Value::Bool(false) => else_term,
            other => {
                return Err(EvalError::TypeMismatch {
                    expected: "bool".to_string(),
                    found: value_kind(&other).to_string(),
                });
            }
        };
        self.state.env = env;
        self.state.control = Control::Eval(branch);
        Ok(StepOutcome::Continue(StepKind::Branch))
    }

    /// Records `value`, then evaluates the argument at index `next`, or
    /// applies the primitive once every argument has a value.
    fn return_prim(
        &mut self,
        value: Value,
        op: String,
        mut done: Vec<Value>,
        args: Rc<[Term]>,
        next: usize,
        env: Environment,
    ) -> Result<StepOutcome, EvalError> {
        done.push(value);
        let Some(operand) = args.get(next).cloned() else {
            self.state.control = Control::Return(apply_prim(&op, &done)?);
            return Ok(StepOutcome::Continue(StepKind::Delta));
        };
        self.state
            .kont
            .push(Frame::PrimArgs(op, done, args, next + 1, env.clone()));
        self.state.env = env;
        self.state.control = Control::Eval(Rc::new(operand));
        Ok(StepOutcome::Continue(StepKind::Push))
    }

    /// Records `value`, then evaluates the field at index `next`, or builds
    /// the constructor value once every field has a value.
    fn return_con(
        &mut self,
        value: Value,
        name: String,
        mut done: Vec<Value>,
        args: Rc<[Term]>,
        next: usize,
        env: Environment,
    ) -> StepOutcome {
        done.push(value);
        let Some(field) = args.get(next).cloned() else {
            self.state.control = Control::Return(Value::con(name, done));
            return StepOutcome::Continue(StepKind::Construct);
        };
        self.state
            .kont
            .push(Frame::ConArgs(name, done, args, next + 1, env.clone()));
        self.state.env = env;
        self.state.control = Control::Eval(Rc::new(field));
        StepOutcome::Continue(StepKind::Push)
    }

    fn return_case(
        &mut self,
        value: Value,
        alts: &[Alt],
        env: Environment,
    ) -> Result<StepOutcome, EvalError> {
        let Value::Con(name, args) = value else {
            return Err(EvalError::TypeMismatch {
                expected: "constructor value".to_string(),
                found: value_kind(&value).to_string(),
            });
        };
        let Some(alt) = alts.iter().find(|alt| alt.con == name) else {
            return Err(EvalError::NoMatchingAlt(name));
        };
        if alt.binders.len() != args.len() {
            return Err(EvalError::TypeMismatch {
                expected: format!("{} constructor fields", alt.binders.len()),
                found: format!("{} fields", args.len()),
            });
        }
        let mut call_env = env;
        for (binder, arg) in alt.binders.iter().zip(args.iter().cloned()) {
            call_env = call_env.extend(binder, arg);
        }
        self.state.env = call_env;
        self.state.control = Control::Eval(Rc::clone(&alt.body));
        Ok(StepOutcome::Continue(StepKind::CaseSelect))
    }
}

/// Runs the machine to completion, or until `fuel` steps elapse.
///
/// `fuel` of `None` runs unbounded (the historical big-step semantics, minus
/// native-stack overflow). `Some(n)` performs at most `n` transitions and
/// returns [`EvalError::StepLimit`] if no value is reached.
///
/// # Errors
/// Propagates any [`EvalError`] raised by a transition, and returns
/// [`EvalError::StepLimit`] when `fuel` is exhausted.
pub fn run(term: &Term, env: &Environment, fuel: Option<usize>) -> Result<Value, EvalError> {
    let mut machine = Machine::new(term, env);
    let mut remaining = fuel;
    loop {
        if matches!(remaining, Some(0)) {
            return Err(EvalError::StepLimit);
        }
        if let Some(steps) = &mut remaining {
            *steps -= 1;
        }
        match machine.step()? {
            StepOutcome::Continue(_) => {}
            StepOutcome::Done(value) => return Ok(value),
        }
    }
}

/// Traces evaluation with raw machine-state snapshots.
///
/// Each nonterminal entry contains the state before its transition. The final
/// entry has kind [`StepKind::Halt`] and contains the completed return state.
///
/// # Errors
/// Propagates an [`EvalError`] from a transition and returns
/// [`EvalError::StepLimit`] when `fuel` is exhausted.
pub fn trace(
    term: &Term,
    env: &Environment,
    fuel: Option<usize>,
) -> Result<Vec<TraceStep>, EvalError> {
    let mut steps = Vec::new();
    trace_with(term, env, fuel, State::clone, |kind, state| {
        steps.push(TraceStep { kind, state });
    })?;
    Ok(steps)
}

/// Traces evaluation without retaining snapshots.
///
/// Before each transition `render` turns the current state into a `T`; after
/// it, `emit` receives the transition's kind and that `T`, or
/// [`StepKind::Halt`] with the completed return state (a `Done` step leaves
/// the state untouched). Only one rendered state is alive at a time. The
/// `emit` sequence equals the `kind`/`state` sequence of [`trace`], and fuel
/// is accounted as in [`run`]: the halting step needs one unit present.
///
/// # Errors
/// Propagates an [`EvalError`] from a transition and returns
/// [`EvalError::StepLimit`] when `fuel` is exhausted.
pub fn trace_with<T>(
    term: &Term,
    env: &Environment,
    fuel: Option<usize>,
    mut render: impl FnMut(&State) -> T,
    mut emit: impl FnMut(StepKind, T),
) -> Result<Value, EvalError> {
    let mut machine = Machine::new(term, env);
    let mut remaining = fuel;
    loop {
        if matches!(remaining, Some(0)) {
            return Err(EvalError::StepLimit);
        }
        let rendered = render(machine.state());
        match machine.step()? {
            StepOutcome::Continue(kind) => {
                emit(kind, rendered);
                if let Some(steps) = &mut remaining {
                    *steps -= 1;
                }
            }
            StepOutcome::Done(value) => {
                emit(StepKind::Halt, rendered);
                return Ok(value);
            }
        }
    }
}

/// Returns textbook Core-term snapshots for reductions and the final value.
#[must_use]
pub fn reduction_terms(steps: &[TraceStep]) -> Vec<String> {
    steps
        .iter()
        .filter(|step| step.is_reduction() || step.kind == StepKind::Halt)
        .map(|step| step.state.readback().to_text())
        .collect()
}

fn value_from_lit(literal: &Lit) -> Value {
    match literal {
        Lit::Int(value) => Value::Int(*value),
        Lit::Bool(value) => Value::Bool(*value),
        Lit::Float(value) => Value::Float(*value),
        Lit::Unit => Value::Unit,
        Lit::Char(value) => Value::Char(*value),
    }
}

fn arity_error(expected: usize, actual: usize) -> EvalError {
    EvalError::TypeMismatch {
        expected: format!("{expected} arguments"),
        found: format!("{actual} arguments"),
    }
}

fn apply_prim(op: &str, values: &[Value]) -> Result<Value, EvalError> {
    match op {
        "+" | "-" | "*" | "/" => apply_arith(op, values),
        "<" => apply_cmp(values),
        "eq" => apply_eq(values),
        "$show_len" | "$show_at" => apply_show(op, values),
        "$show_string" => apply_show_string(values),
        _ => Err(EvalError::TypeMismatch {
            expected: "primitive".to_string(),
            found: op.to_string(),
        }),
    }
}

fn apply_arith(op: &str, values: &[Value]) -> Result<Value, EvalError> {
    let [lhs, rhs] = values else {
        return Err(arity_error(2, values.len()));
    };
    match (lhs, rhs) {
        (Value::Int(lhs), Value::Int(rhs)) => apply_int_arith(op, *lhs, *rhs),
        (Value::Float(lhs), Value::Float(rhs)) => apply_float_arith(op, *lhs, *rhs),
        _ => {
            let expected = if matches!(lhs, Value::Float(_)) {
                "float"
            } else {
                "int"
            };
            let found = if matches!(lhs, Value::Int(_) | Value::Float(_)) {
                value_kind(rhs)
            } else {
                value_kind(lhs)
            };
            Err(EvalError::TypeMismatch {
                expected: expected.to_string(),
                found: found.to_string(),
            })
        }
    }
}

/// `Float` arithmetic, mirroring the surface evaluator's `eval_binop`
/// (`crates/parlang/src/eval.rs`): plain IEEE 754 `+`, `-`, `*`, and `/`,
/// except that dividing by `0.0` (or `-0.0`) is [`EvalError::DivisionByZero`].
fn apply_float_arith(op: &str, lhs: f64, rhs: f64) -> Result<Value, EvalError> {
    match op {
        "+" => Ok(Value::Float(lhs + rhs)),
        "-" => Ok(Value::Float(lhs - rhs)),
        "*" => Ok(Value::Float(lhs * rhs)),
        "/" => {
            if rhs == 0.0 {
                Err(EvalError::DivisionByZero)
            } else {
                Ok(Value::Float(lhs / rhs))
            }
        }
        _ => Err(EvalError::TypeMismatch {
            expected: "primitive".to_string(),
            found: op.to_string(),
        }),
    }
}

/// Checked `Int` arithmetic: overflow is [`EvalError::ArithmeticOverflow`]
/// and dividing by zero is [`EvalError::DivisionByZero`].
fn apply_int_arith(op: &str, lhs: i64, rhs: i64) -> Result<Value, EvalError> {
    let result = match op {
        "+" => lhs.checked_add(rhs),
        "-" => lhs.checked_sub(rhs),
        "*" => lhs.checked_mul(rhs),
        "/" => {
            if rhs == 0 {
                return Err(EvalError::DivisionByZero);
            }
            lhs.checked_div(rhs)
        }
        _ => {
            return Err(EvalError::TypeMismatch {
                expected: "primitive".to_string(),
                found: op.to_string(),
            });
        }
    };
    result.map(Value::Int).ok_or(EvalError::ArithmeticOverflow)
}

fn apply_cmp(values: &[Value]) -> Result<Value, EvalError> {
    let [lhs, rhs] = values else {
        return Err(arity_error(2, values.len()));
    };
    match (lhs, rhs) {
        (Value::Int(lhs), Value::Int(rhs)) => Ok(Value::Bool(lhs < rhs)),
        (Value::Char(lhs), Value::Char(rhs)) => Ok(Value::Bool(lhs < rhs)),
        (Value::Float(lhs), Value::Float(rhs)) => Ok(Value::Bool(lhs < rhs)),
        _ => {
            let (expected, found) = match lhs {
                Value::Int(_) | Value::Char(_) | Value::Float(_) => {
                    (value_kind(lhs), value_kind(rhs))
                }
                _ => ("int, char or float", value_kind(lhs)),
            };
            Err(EvalError::TypeMismatch {
                expected: expected.to_string(),
                found: found.to_string(),
            })
        }
    }
}

fn apply_eq(values: &[Value]) -> Result<Value, EvalError> {
    let [lhs, rhs] = values else {
        return Err(arity_error(2, values.len()));
    };
    match (lhs, rhs) {
        (Value::Int(lhs), Value::Int(rhs)) => Ok(Value::Bool(lhs == rhs)),
        (Value::Bool(lhs), Value::Bool(rhs)) => Ok(Value::Bool(lhs == rhs)),
        (Value::Unit, Value::Unit) => Ok(Value::Bool(true)),
        (Value::Char(lhs), Value::Char(rhs)) => Ok(Value::Bool(lhs == rhs)),
        (Value::Float(lhs), Value::Float(rhs)) => Ok(Value::Bool(lhs.to_bits() == rhs.to_bits())),
        (Value::Closure(_) | Value::RecClosure(_) | Value::Con(_, _), _)
        | (_, Value::Closure(_) | Value::RecClosure(_) | Value::Con(_, _)) => {
            Err(EvalError::NotComparable(value_kind(lhs).to_string()))
        }
        _ => Err(EvalError::TypeMismatch {
            expected: value_kind(lhs).to_string(),
            found: value_kind(rhs).to_string(),
        }),
    }
}

/// The number of arguments the reserved primitive `op` takes: one for
/// `$show_len`, two for every other primitive.
fn prim_arity(op: &str) -> usize {
    match crate::show_text::prim_shape(op) {
        Some(false) => 1,
        _ => 2,
    }
}

/// The built-in `Show` text primitives (TM-8b): `$show_len v` and
/// `$show_at v i` give the length and the `i`-th char of the `show` text of
/// an `Int`, `Float` or `Char` (see `crate::show_text`).
fn apply_show(op: &str, values: &[Value]) -> Result<Value, EvalError> {
    let Some(indexed) = crate::show_text::prim_shape(op) else {
        return Err(EvalError::TypeMismatch {
            expected: "primitive".to_string(),
            found: op.to_string(),
        });
    };
    let (subject, index) = match (indexed, values) {
        (false, [subject]) => (subject, None),
        (true, [subject, Value::Int(index)]) => (subject, Some(*index)),
        _ => {
            return Err(EvalError::TypeMismatch {
                expected: format!("{op} arguments"),
                found: values.iter().map(value_kind).collect::<Vec<_>>().join(", "),
            });
        }
    };
    let text = match subject {
        Value::Int(n) => crate::show_text::int_text(*n),
        Value::Float(x) => crate::show_text::float_text(*x),
        Value::Char(c) => crate::show_text::char_text(*c),
        _ => {
            return Err(EvalError::TypeMismatch {
                expected: "showable base value".to_string(),
                found: value_kind(subject).to_string(),
            });
        }
    };
    match index {
        None => crate::show_text::text_len(&text)
            .map(Value::Int)
            .ok_or(EvalError::ArithmeticOverflow),
        Some(index) => crate::show_text::text_at(&text, index)
            .map(Value::Char)
            .ok_or_else(|| EvalError::TypeMismatch {
                expected: format!("index below {}", text.chars().count()),
                found: index.to_string(),
            }),
    }
}

/// The native string `show` primitive `$show_string q xs` (LB-6): walks the
/// `List Char` `xs` in a loop and returns its quoted, escaped `show` text
/// (`crate::show_text::string_text`) as a list built with the constructor
/// names of the one-char string `q`, in a single delta step.
fn apply_show_string(values: &[Value]) -> Result<Value, EvalError> {
    let [quote, list] = values else {
        return Err(arity_error(2, values.len()));
    };
    let (cons_name, nil_name) =
        show_string_names(quote).ok_or_else(|| EvalError::TypeMismatch {
            expected: "one-char string".to_string(),
            found: value_kind(quote).to_string(),
        })?;
    let chars = show_string_chars(list).ok_or_else(|| EvalError::TypeMismatch {
        expected: "char list".to_string(),
        found: value_kind(list).to_string(),
    })?;
    let text = crate::show_text::string_text(&chars);
    Ok(text
        .chars()
        .rev()
        .fold(Value::con(nil_name, Vec::new()), |tail, c| {
            Value::con(cons_name, vec![Value::Char(c), tail])
        }))
}

/// The cons and nil constructor names of the one-char string `quote`
/// (`Cons c Nil` under any names); `None` for any other shape.
fn show_string_names(quote: &Value) -> Option<(&str, &str)> {
    let Value::Con(cons_name, fields) = quote else {
        return None;
    };
    match &fields[..] {
        [Value::Char(_), Value::Con(nil_name, rest)] if rest.is_empty() => {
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
        let Value::Con(_, fields) = node else {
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

fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::Int(_) => "int",
        Value::Bool(_) => "bool",
        Value::Unit => "unit",
        Value::Char(_) => "char",
        Value::Float(_) => "float",
        Value::Closure(_) => "closure",
        Value::RecClosure(_) => "recclosure",
        Value::Con(_, _) => "con",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base_type::BaseType;
    use crate::builder::{app, base_ty, con, fun_ty, int, lam, letrec, var};

    /// An `if` with two arguments reports the arity error unchanged now that
    /// `eval_if` borrows its shared argument slice.
    #[test]
    fn if_with_two_arguments_is_an_arity_error() {
        let term = Term::Con(
            "if".to_string(),
            Vec::new(),
            Rc::from([Term::Lit(Lit::Bool(true)), Term::Lit(Lit::Int(1))]),
        );
        let result = run(&term, &Environment::new(), None);
        assert!(
            matches!(
                &result,
                Err(EvalError::TypeMismatch { expected, found })
                    if expected == "3 arguments" && found == "2 arguments"
            ),
            "unexpected result: {result:?}"
        );
    }

    #[test]
    fn displays_machine_state_and_step_kind() -> Result<(), crate::error::BuildError> {
        assert_eq!(StepKind::Beta.to_string(), "beta");
        let term = app(
            lam("x", BaseType::Int, con("+", vec![var("x")?, int(1)])?)?,
            int(2),
        );
        let mut machine = Machine::new(&term, &Environment::new());
        let initial = machine.state().to_string();
        assert!(initial.contains("eval"));
        assert!(initial.contains("kont: []"));
        assert!(matches!(machine.step(), Ok(StepOutcome::Continue(_))));
        assert!(machine.state().to_string().contains("AppArg(2)"));
        Ok(())
    }

    /// `trace_with` emits the `trace` kind/state sequence, and `trace`,
    /// `trace_with` and `run` share one fuel boundary.
    #[test]
    fn trace_with_matches_trace_and_run() -> Result<(), Box<dyn std::error::Error>> {
        let term = con("+", vec![int(1), int(2)])?;
        let env = Environment::new();
        let steps = trace(&term, &env, None)?;
        let needed = steps.len();
        let expected: Vec<(StepKind, String)> = steps
            .iter()
            .map(|step| (step.kind, step.state.to_string()))
            .collect();
        let mut seen = Vec::new();
        let value = trace_with(
            &term,
            &env,
            Some(needed),
            ToString::to_string,
            |kind, text| seen.push((kind, text)),
        )?;
        assert!(matches!(value, Value::Int(3)));
        assert_eq!(seen, expected);
        let short = Some(needed - 1);
        assert!(matches!(
            trace(&term, &env, short),
            Err(EvalError::StepLimit)
        ));
        assert!(matches!(
            trace_with(&term, &env, short, |_| (), |_kind, ()| {}),
            Err(EvalError::StepLimit)
        ));
        assert!(matches!(run(&term, &env, Some(needed)), Ok(Value::Int(3))));
        assert!(matches!(run(&term, &env, short), Err(EvalError::StepLimit)));
        Ok(())
    }

    #[test]
    fn trace_halts_without_being_a_reduction() {
        assert_eq!(StepKind::Halt.to_string(), "halt");
        let steps = trace(&int(1), &Environment::new(), None);
        assert!(matches!(
            steps,
            Ok(ref entries)
                if matches!(entries.last(), Some(step) if step.kind == StepKind::Halt
                    && !step.is_reduction())
        ));
    }

    #[test]
    fn done_keeps_return_control_in_place() -> Result<(), Box<dyn std::error::Error>> {
        let term = con("+", vec![int(1), int(2)])?;
        let mut machine = Machine::new(&term, &Environment::new());
        let mut result = None;
        for _ in 0..16 {
            if let StepOutcome::Done(value) = machine.step()? {
                result = Some(value);
                break;
            }
        }
        assert!(matches!(result, Some(Value::Int(3))));
        assert!(matches!(
            machine.state().control,
            Control::Return(Value::Int(3))
        ));
        assert!(machine.state().kont.is_empty());
        assert!(matches!(machine.step()?, StepOutcome::Done(Value::Int(3))));
        Ok(())
    }

    fn factorial_term(input: i64) -> Result<Term, crate::error::BuildError> {
        let is_zero = con("eq", vec![var("n")?, int(0)])?;
        let decrement = con("-", vec![var("n")?, int(1)])?;
        let recursive_call = app(var("fac")?, decrement);
        let product = con("*", vec![var("n")?, recursive_call])?;
        let body = con("if", vec![is_zero, int(1), product])?;
        let function = lam("n", BaseType::Int, body)?;
        let call = app(var("fac")?, int(input));
        let int_to_int = fun_ty(base_ty(BaseType::Int), base_ty(BaseType::Int));
        letrec("fac", int_to_int, function, call)
    }

    fn countdown_term(input: i64) -> Result<Term, crate::error::BuildError> {
        let is_zero = con("eq", vec![var("n")?, int(0)])?;
        let decrement = con("-", vec![var("n")?, int(1)])?;
        let recursive_call = app(var("f")?, decrement);
        let body = con("if", vec![is_zero, int(0), recursive_call])?;
        let function = lam("n", BaseType::Int, body)?;
        let call = app(var("f")?, int(input));
        let int_to_int = fun_ty(base_ty(BaseType::Int), base_ty(BaseType::Int));
        letrec("f", int_to_int, function, call)
    }

    fn sum_term(input: i64) -> Result<Term, crate::error::BuildError> {
        let is_zero = con("eq", vec![var("n")?, int(0)])?;
        let decrement = con("-", vec![var("n")?, int(1)])?;
        let recursive_call = app(var("s")?, decrement);
        let sum = con("+", vec![var("n")?, recursive_call])?;
        let body = con("if", vec![is_zero, int(0), sum])?;
        let function = lam("n", BaseType::Int, body)?;
        let call = app(var("s")?, int(input));
        let int_to_int = fun_ty(base_ty(BaseType::Int), base_ty(BaseType::Int));
        letrec("s", int_to_int, function, call)
    }

    fn divergent_term() -> Result<Term, crate::error::BuildError> {
        let body = app(var("f")?, var("x")?);
        let function = lam("x", BaseType::Int, body)?;
        let call = app(var("f")?, int(0));
        let int_to_int = fun_ty(base_ty(BaseType::Int), base_ty(BaseType::Int));
        letrec("f", int_to_int, function, call)
    }

    fn run_prim(op: &str, args: Vec<Term>) -> Result<Value, EvalError> {
        let term = con(op, args).map_err(|e| EvalError::TypeMismatch {
            expected: "buildable term".to_string(),
            found: e.to_string(),
        })?;
        run(&term, &Environment::new(), None)
    }

    #[test]
    fn float_arithmetic_matches_surface_semantics() {
        use crate::builder::float;
        assert_eq!(
            run_prim("+", vec![float(1.5), float(2.0)]),
            Ok(Value::Float(3.5))
        );
        assert_eq!(
            run_prim("-", vec![float(5.5), float(2.0)]),
            Ok(Value::Float(3.5))
        );
        assert_eq!(
            run_prim("*", vec![float(1.5), float(3.0)]),
            Ok(Value::Float(4.5))
        );
        assert_eq!(
            run_prim("/", vec![float(7.0), float(2.0)]),
            Ok(Value::Float(3.5))
        );
    }

    #[test]
    fn show_text_primitives_evaluate() {
        use crate::builder::{char_, float};
        assert_eq!(run_prim("$show_len", vec![int(-5)]), Ok(Value::Int(2)));
        assert_eq!(
            run_prim("$show_at", vec![int(-5), int(1)]),
            Ok(Value::Char('5'))
        );
        assert_eq!(run_prim("$show_len", vec![float(1.0)]), Ok(Value::Int(3)));
        assert_eq!(
            run_prim("$show_at", vec![char_('a'), int(1)]),
            Ok(Value::Char('a'))
        );

        assert!(run_prim("$show_at", vec![int(7), int(1)]).is_err());
        assert!(run_prim("$show_len", vec![int(7), int(1)]).is_err());
    }

    #[test]
    fn show_string_primitive_evaluates() -> Result<(), crate::error::BuildError> {
        use crate::builder::char_;
        let list = |text: &str| -> Result<Term, crate::error::BuildError> {
            let mut term = con("#prelude.Nil", vec![])?;
            for c in text.chars().rev() {
                term = con("#prelude.Cons", vec![char_(c), term])?;
            }
            Ok(term)
        };
        let value = |text: &str| {
            text.chars()
                .rev()
                .fold(Value::con("#prelude.Nil", Vec::new()), |tail, c| {
                    Value::con("#prelude.Cons", vec![Value::Char(c), tail])
                })
        };
        assert_eq!(prim_arity("$show_string"), 2);
        assert_eq!(
            run_prim("$show_string", vec![list("\"")?, list("hi\"")?]),
            Ok(value("\"hi\\\"\""))
        );
        assert_eq!(
            run_prim("$show_string", vec![list("\"")?, list("")?]),
            Ok(value("\"\""))
        );
        assert_eq!(
            run_prim("$show_string", vec![list("\"")?, list("a\\\n\t")?]),
            Ok(value("\"a\\\\\\n\\t\""))
        );
        assert!(run_prim("$show_string", vec![list("\"")?, int(1)]).is_err());
        assert!(run_prim("$show_string", vec![int(1), list("a")?]).is_err());
        assert!(run_prim("$show_string", vec![list("\"")?]).is_err());
        Ok(())
    }

    #[test]
    fn float_division_by_zero_errors_like_surface() {
        use crate::builder::float;
        assert_eq!(
            run_prim("/", vec![float(1.0), float(0.0)]),
            Err(EvalError::DivisionByZero)
        );
        assert_eq!(
            run_prim("/", vec![float(1.0), float(-0.0)]),
            Err(EvalError::DivisionByZero)
        );
    }

    #[test]
    fn float_less_than_follows_ieee() {
        use crate::builder::float;
        assert_eq!(
            run_prim("<", vec![float(1.5), float(2.5)]),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            run_prim("<", vec![float(2.5), float(1.5)]),
            Ok(Value::Bool(false))
        );
        assert_eq!(
            run_prim("<", vec![float(f64::NAN), float(1.0)]),
            Ok(Value::Bool(false))
        );
    }

    #[test]
    fn mixed_int_float_arithmetic_is_type_mismatch() {
        use crate::builder::float;
        assert_eq!(
            run_prim("+", vec![int(1), float(2.0)]),
            Err(EvalError::TypeMismatch {
                expected: "int".to_string(),
                found: "float".to_string()
            })
        );
        assert_eq!(
            run_prim("+", vec![float(2.0), int(1)]),
            Err(EvalError::TypeMismatch {
                expected: "float".to_string(),
                found: "int".to_string()
            })
        );
        assert!(matches!(
            run_prim("<", vec![float(1.0), int(2)]),
            Err(EvalError::TypeMismatch { .. })
        ));
    }

    #[test]
    fn recursive_helper_terms_lint_at_int() -> Result<(), crate::error::BuildError> {
        let env = crate::lint::LintEnv::new();
        let terms = [
            factorial_term(3)?,
            countdown_term(3)?,
            sum_term(3)?,
            divergent_term()?,
        ];
        for term in &terms {
            assert_eq!(crate::lint::lint(term, &env), Ok(base_ty(BaseType::Int)));
        }
        Ok(())
    }

    #[test]
    fn deep_countdown_20k() -> Result<(), crate::error::BuildError> {
        let term = countdown_term(20_000)?;
        assert_eq!(run(&term, &Environment::new(), None), Ok(Value::Int(0)));
        Ok(())
    }

    #[test]
    fn deep_nontail_sum_5k() -> Result<(), crate::error::BuildError> {
        let term = sum_term(5_000)?;
        assert_eq!(
            run(&term, &Environment::new(), None),
            Ok(Value::Int(12_502_500))
        );
        Ok(())
    }

    #[test]
    fn step_limit_diverges() -> Result<(), crate::error::BuildError> {
        let term = divergent_term()?;
        assert_eq!(
            run(&term, &Environment::new(), Some(1_000)),
            Err(EvalError::StepLimit)
        );
        Ok(())
    }

    #[test]
    fn no_limit_still_terminates() -> Result<(), crate::error::BuildError> {
        let term = factorial_term(5)?;
        assert_eq!(run(&term, &Environment::new(), None), Ok(Value::Int(120)));
        Ok(())
    }

    /// Cloning a `Value::Closure` shares its `ClosureData` through `Rc`.
    #[test]
    fn cloned_closure_shares_its_payload() -> Result<(), crate::error::BuildError> {
        let closure = Value::Closure(std::rc::Rc::new(ClosureData {
            param: "x".to_string(),
            param_ty: base_ty(BaseType::Int),
            body: Rc::new(var("x")?),
            env: Environment::new(),
        }));
        let copy = closure.clone();
        assert!(matches!(
            (&closure, &copy),
            (Value::Closure(left), Value::Closure(right)) if std::rc::Rc::ptr_eq(left, right)
        ));
        Ok(())
    }

    /// Applying a closure enters the body it shares with its `Lam` term, so
    /// no copy of the body is made.
    #[test]
    fn applied_closure_shares_the_lambda_body() -> Result<(), Box<dyn std::error::Error>> {
        let function = lam("x", BaseType::Int, con("+", vec![var("x")?, int(1)])?)?;
        let Term::Lam(_, _, body) = &function else {
            return Err("lam builds a Lam".into());
        };
        let body = Rc::clone(body);
        let term = app(function, int(2));
        let mut machine = Machine::new(&term, &Environment::new());
        for _ in 0..5 {
            assert!(matches!(machine.step()?, StepOutcome::Continue(_)));
        }
        assert!(matches!(
            &machine.state().control,
            Control::Eval(current) if Rc::ptr_eq(current, &body)
        ));
        Ok(())
    }

    /// A shared `RecClosure` still recurses correctly.
    #[test]
    fn shared_rec_closure_computes_factorial() -> Result<(), crate::error::BuildError> {
        let term = factorial_term(10)?;
        assert_eq!(
            run(&term, &Environment::new(), None),
            Ok(Value::Int(3_628_800))
        );
        Ok(())
    }

    #[test]
    fn step_kind_display_names_case_select_and_erase() {
        assert_eq!(StepKind::CaseSelect.to_string(), "caseselect");
        assert_eq!(StepKind::Erase.to_string(), "erase");
    }

    /// A state paused inside a constructor or a `case` renders its frame.
    #[test]
    fn frame_display_renders_con_args_and_case_alts() -> Result<(), Box<dyn std::error::Error>> {
        use crate::builder::{alt, case_};
        let pair = con("Pair", vec![int(1), int(2)])?;
        let mut machine = Machine::new(&pair, &Environment::new());
        assert!(matches!(machine.step()?, StepOutcome::Continue(_)));
        let paused_pair = machine.state().to_string();
        assert!(paused_pair.contains("ConArgs(Pair, [], [2])"));

        let scrutinee = con("Nil", vec![])?;
        let term = case_(scrutinee, vec![alt("Nil", &[], int(0))?]);
        let mut machine = Machine::new(&term, &Environment::new());
        assert!(matches!(machine.step()?, StepOutcome::Continue(_)));
        let paused_case = machine.state().to_string();
        assert!(paused_case.contains("CaseAlts(1 alts)"));
        Ok(())
    }

    #[test]
    fn letrec_of_a_non_lambda_is_a_type_mismatch() -> Result<(), crate::error::BuildError> {
        let term = letrec("f", base_ty(BaseType::Int), int(1), var("f")?)?;
        assert_eq!(
            run(&term, &Environment::new(), None),
            Err(EvalError::TypeMismatch {
                expected: "lambda".to_string(),
                found: "non-lambda".to_string()
            })
        );
        Ok(())
    }

    #[test]
    fn if_on_a_non_bool_condition_is_a_type_mismatch() {
        assert_eq!(
            run_prim("if", vec![int(1), int(2), int(3)]),
            Err(EvalError::TypeMismatch {
                expected: "bool".to_string(),
                found: "int".to_string()
            })
        );
    }

    #[test]
    fn case_on_a_non_constructor_is_a_type_mismatch() -> Result<(), crate::error::BuildError> {
        use crate::builder::{alt, case_};
        let term = case_(int(1), vec![alt("Nil", &[], int(0))?]);
        assert_eq!(
            run(&term, &Environment::new(), None),
            Err(EvalError::TypeMismatch {
                expected: "constructor value".to_string(),
                found: "int".to_string()
            })
        );
        Ok(())
    }

    #[test]
    fn arithmetic_on_a_non_number_reports_the_left_kind() {
        use crate::builder::bool_;
        assert_eq!(
            run_prim("+", vec![bool_(true), int(1)]),
            Err(EvalError::TypeMismatch {
                expected: "int".to_string(),
                found: "bool".to_string()
            })
        );
    }

    /// `<` mismatches name the ordered left operand kind, or every ordered
    /// kind when the left operand is not ordered.
    #[test]
    fn less_than_mismatch_names_the_ordered_left_kind() {
        use crate::builder::{bool_, char_, float};
        let mismatch = |expected: &str, found: &str| -> Result<Value, EvalError> {
            Err(EvalError::TypeMismatch {
                expected: expected.to_string(),
                found: found.to_string(),
            })
        };
        assert_eq!(
            run_prim("<", vec![float(1.0), char_('a')]),
            mismatch("float", "char")
        );
        assert_eq!(
            run_prim("<", vec![char_('a'), int(1)]),
            mismatch("char", "int")
        );
        assert_eq!(
            run_prim("<", vec![int(1), bool_(true)]),
            mismatch("int", "bool")
        );
        assert_eq!(
            run_prim("<", vec![bool_(true), int(1)]),
            mismatch("int, char or float", "bool")
        );
    }

    #[test]
    fn eq_on_units_is_true() {
        use crate::builder::unit;
        let equal = run_prim("eq", vec![unit(), unit()]);
        assert_eq!(equal, Ok(Value::Bool(true)));
    }

    #[test]
    fn show_primitives_reject_bad_arguments() {
        use crate::builder::bool_;
        assert_eq!(
            run_prim("$show_at", vec![int(7), bool_(true)]),
            Err(EvalError::TypeMismatch {
                expected: "$show_at arguments".to_string(),
                found: "int, bool".to_string()
            })
        );
        assert_eq!(
            run_prim("$show_len", vec![bool_(true)]),
            Err(EvalError::TypeMismatch {
                expected: "showable base value".to_string(),
                found: "bool".to_string()
            })
        );
    }

    /// `$show_string` rejects a malformed quote string and a list node whose
    /// fields are not a `Char` head and a tail.
    #[test]
    fn show_string_rejects_malformed_shapes() -> Result<(), crate::error::BuildError> {
        use crate::builder::char_;
        let quote = con("Cons", vec![char_('"'), con("Nil", vec![])?])?;
        let bad_quote = con("Q", vec![int(1)])?;
        let bad_list = con("Cons", vec![int(1), con("Nil", vec![])?])?;
        assert_eq!(
            run_prim("$show_string", vec![bad_quote, con("Nil", vec![])?]),
            Err(EvalError::TypeMismatch {
                expected: "one-char string".to_string(),
                found: "con".to_string()
            })
        );
        assert_eq!(
            run_prim("$show_string", vec![quote, bad_list]),
            Err(EvalError::TypeMismatch {
                expected: "char list".to_string(),
                found: "con".to_string()
            })
        );
        Ok(())
    }

    #[test]
    fn value_kind_names_every_value() -> Result<(), Box<dyn std::error::Error>> {
        let int_to_int = fun_ty(base_ty(BaseType::Int), base_ty(BaseType::Int));
        let function = lam("n", BaseType::Int, var("n")?)?;
        let term = letrec("f", int_to_int, function, var("f")?)?;
        let rec = run(&term, &Environment::new(), None)?;
        assert_eq!(value_kind(&rec), "recclosure");
        assert_eq!(value_kind(&Value::Unit), "unit");
        assert_eq!(value_kind(&Value::Char('a')), "char");
        assert_eq!(value_kind(&Value::con("Nil", Vec::new())), "con");
        Ok(())
    }
}
