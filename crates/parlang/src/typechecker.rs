/// Hindley-Milner type inference implementation
use crate::ast::{BinOp, Decl, Expr, Literal, Pattern, Program};
use crate::typed_ast::{
    TypedDecl, TypedExpr, TypedExprKind, TypedMatchArm, TypedPattern, TypedPatternKind,
    TypedProgram,
};
use crate::types::{Constraint, Type, TypeScheme, TypeVar};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

/// Sum type constructor information
#[derive(Debug, Clone)]
pub struct ConstructorInfo {
    /// Type parameters (e.g., `["a", "b"]` for `Either a b`)
    pub type_params: Vec<String>,
    /// Payload types for this constructor
    pub payload_types: Vec<crate::ast::TypeAnnotation>,
    /// Name of the sum type this constructor belongs to
    pub sum_type_name: String,
}

/// Type environment (Γ) mapping variables to type schemes
#[derive(Debug, Clone)]
pub struct TypeEnv {
    /// Top-level and REPL-persisted bindings, `Rc`-shared and copied on
    /// write with `Rc::make_mut`, so cloning an environment never copies them.
    bindings: Rc<HashMap<String, TypeScheme>>,
    /// Bindings local to the expression being inferred (lambda parameters,
    /// `let` and `rec` names, match-arm variables), copied on write like
    /// `bindings`. A local shadows a top-level binding of the same name and
    /// `bind` drops the local it replaces, so the visible scheme of a name is
    /// always the one bound last.
    locals: Rc<HashMap<String, TypeScheme>>,
    /// A superset of every type variable mentioned in `bindings` (types and
    /// constraint arguments, quantified variables included): a substitution
    /// binding none of them leaves `bindings` unchanged. Copied on write.
    top_level_vars: Rc<HashSet<TypeVar>>,
    /// A superset of the free (unquantified) type variables of the schemes
    /// in `bindings`, ignoring shadowing: when empty, `bindings` adds nothing
    /// to `free_vars`. Copied on write.
    top_level_free: Rc<HashSet<TypeVar>>,
    /// Fresh type-variable counter, shared by every clone like `wanted`, so
    /// a variable issued inside a cloned environment is never issued again.
    next_var: Rc<Cell<usize>>,
    /// The six tables from here to `methods` change rarely: they are
    /// `Rc`-shared and copied on write with `Rc::make_mut`, so cloning an
    /// environment copies none of them (nor the binding tables above).
    type_aliases: Rc<HashMap<String, Type>>,
    /// Constructor information: maps constructor name to its type info
    constructors: Rc<HashMap<String, ConstructorInfo>>,
    /// Declared data types: maps type name to its parameter kinds
    data_kinds: Rc<HashMap<String, Vec<parlang_core::Kind>>>,
    /// Instances per class name: the built-in `Eq` instances, then user
    /// instances in declaration order.
    instances: Rc<HashMap<String, Vec<InstanceInfo>>>,
    /// Declared classes by name, seeded with the built-in `Eq`.
    classes: Rc<HashMap<String, ClassInfo>>,
    /// Class methods by name, with their owning class and constrained scheme.
    methods: Rc<HashMap<String, MethodInfo>>,
    /// Class methods referenced by name, shared by every clone like `wanted`.
    method_uses: MethodUses,
    /// Wanted class constraints not yet discharged or generalized, shared by
    /// every clone of this environment (see `WantedConstraints`).
    wanted: WantedConstraints,
    /// Constructors string literals desugar to in the last program checked
    /// successfully, copied from `Program::strings`.
    strings: crate::ast::StringNames,
    /// Owner of the string type that the built-in instance
    /// `Show a => Show (Owner a)` is currently seeded for, if any (see
    /// `refresh_show_list_instance`).
    show_list: Option<String>,
}

/// Shared accumulator of wanted class constraints.
///
/// Inference clones `TypeEnv` at many sites; sharing one buffer through `Rc`
/// keeps constraints emitted inside a clone visible to the enclosing scope.
/// Invariant: every access is one short `borrow` or `borrow_mut` that never
/// calls back into inference, so two borrows can never overlap.
type WantedConstraints = Rc<RefCell<Vec<Constraint>>>;

/// Shared accumulator of the class-method names that an `Expr::Var` resolved
/// to because no binding shadows them, deduplicated in first-use order. Same
/// borrow invariant as `WantedConstraints`.
type MethodUses = Rc<RefCell<Vec<String>>>;

/// A type class: its parameter, the parameter's inferred kind and its
/// method schemes in declaration order.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassInfo {
    /// Name of the class parameter as written, e.g. `a`.
    pub param: String,
    /// Inferred kind of the class parameter (`*` for `Eq`).
    pub param_kind: parlang_core::Kind,
    /// Each method name with its constrained scheme `forall p. C p => ty`.
    pub methods: Vec<(String, TypeScheme)>,
    /// Direct superclass names in declaration order (empty for `Eq`).
    pub superclasses: Vec<String>,
}

/// A class method: its owning class and its constrained scheme.
#[derive(Debug, Clone, PartialEq)]
pub struct MethodInfo {
    /// Name of the class declaring this method.
    pub class: String,
    /// Scheme quantifying the class parameter first, under `Class param`.
    pub scheme: TypeScheme,
}

/// A class instance: its `head` and its `context` over the head's variables.
#[derive(Debug, Clone, PartialEq)]
struct InstanceInfo {
    /// Instance head, e.g. `Option t3` for `instance Eq (Option a)`.
    head: Type,
    /// Constraints the head's variables must satisfy, e.g. `Eq t3`.
    context: Vec<Constraint>,
}

impl TypeEnv {
    pub fn new() -> Self {
        let (classes, methods) = builtin_classes();
        TypeEnv {
            bindings: Rc::default(),
            locals: Rc::default(),
            top_level_vars: Rc::default(),
            top_level_free: Rc::default(),
            next_var: Rc::default(),
            type_aliases: Rc::new(HashMap::from([(ORDERING.to_string(), ordering_type())])),
            constructors: Rc::new(builtin_constructors()),
            data_kinds: Rc::new(HashMap::from([(ORDERING.to_string(), Vec::new())])),
            instances: Rc::new(builtin_instances()),
            classes: Rc::new(classes),
            methods: Rc::new(methods),
            method_uses: Rc::default(),
            wanted: Rc::default(),
            strings: crate::ast::StringNames::default(),
            show_list: None,
        }
    }

    /// Generate a fresh type variable
    pub fn fresh_var(&mut self) -> Type {
        let index = self.next_var.get();
        self.next_var.set(index.saturating_add(1));

        Type::Var(TypeVar(index))
    }

    /// Advance the fresh-variable counter past an existing type variable.
    fn advance_past(&mut self, var: &TypeVar) {
        self.next_var
            .set(self.next_var.get().max(var.0.saturating_add(1)));
    }

    /// Look up a variable and instantiate its type scheme
    pub fn lookup(&mut self, name: &str) -> Option<Type> {
        let scheme = self.binding_scheme(name)?.clone();
        Some(self.instantiate(&scheme))
    }

    /// Look up a variable, instantiate its type scheme, and also return the
    /// fresh instantiation types, one per quantified variable in
    /// `TypeScheme::vars` order (empty for a monomorphic binding).
    pub fn lookup_instantiated(&mut self, name: &str) -> Option<(Type, Vec<Type>)> {
        let scheme = self.binding_scheme(name)?.clone();
        Some(self.instantiate_with_args(&scheme))
    }

    /// Instantiate the scheme of the class method `name` like
    /// `lookup_instantiated` (its class constraint becomes wanted) and record
    /// the use. Callers try `binding_scheme` first (locals, then top-level
    /// bindings), so any binding shadows a method.
    fn lookup_method(&mut self, name: &str) -> Option<(Type, Vec<Type>)> {
        let scheme = self.methods.get(name)?.scheme.clone();
        self.record_method_use(name);
        Some(self.instantiate_with_args(&scheme))
    }

    /// Record a use of the class method `name`, once, in the shared accumulator.
    fn record_method_use(&self, name: &str) {
        let mut uses = self.method_uses.borrow_mut();
        if !uses.iter().any(|used| used == name) {
            uses.push(name.to_string());
        }
    }

    /// The class named `name`, if declared (the built-in `Eq` included).
    pub fn class_info(&self, name: &str) -> Option<&ClassInfo> {
        self.classes.get(name)
    }

    /// The class method named `name`, if any class declares it.
    pub fn method_info(&self, name: &str) -> Option<&MethodInfo> {
        self.methods.get(name)
    }

    /// The constructors string literals desugar to in the last program this
    /// environment checked successfully (`Cons` and `Nil` by default).
    pub fn strings(&self) -> &crate::ast::StringNames {
        &self.strings
    }

    /// The owner of the string type (e.g. `List`) that the built-in
    /// instance `Show a => Show (Owner a)` is seeded for, or `None` when
    /// none is: no string type, a user `show` method, or a user `Show`
    /// instance already covering that owner.
    pub fn show_list_owner(&self) -> Option<&str> {
        self.show_list.as_deref()
    }

    /// The type string literals have under `strings`: the owner of the
    /// cons constructor applied to `Char`. `None` when either string
    /// constructor is unknown, the two have different owners, or the
    /// owner does not take exactly one type parameter.
    pub fn string_type(&self) -> Option<Type> {
        let cons = self.constructors.get(&self.strings.cons)?;
        let nil = self.constructors.get(&self.strings.nil)?;
        if cons.type_params.len() != 1 || nil.sum_type_name != cons.sum_type_name {
            return None;
        }
        Some(Type::SumType(cons.sum_type_name.clone(), vec![Type::Char]))
    }

    /// The error for a variable `name` that is neither bound nor a method:
    /// `NoStringType` for the built-in `show` (only missing while the
    /// program has no string type), else `UnboundVariable`.
    fn unbound_variable(&self, name: &str) -> TypeError {
        if name == SHOW_METHOD {
            return TypeError::NoStringType {
                cons: self.strings.cons.clone(),
                nil: self.strings.nil.clone(),
            };
        }
        TypeError::UnboundVariable(name.to_string())
    }

    /// The scheme bound to `name`, if any: a local binding, else a
    /// top-level or REPL-persisted one, with its class constraints. Class
    /// methods live in `method_info` instead.
    pub fn binding_scheme(&self, name: &str) -> Option<&TypeScheme> {
        self.locals.get(name).or_else(|| self.bindings.get(name))
    }

    /// Every visible binding scheme: each local, then each top-level
    /// binding that no local shadows.
    fn visible_schemes(&self) -> impl Iterator<Item = &TypeScheme> {
        let top_level = self
            .bindings
            .iter()
            .filter(move |(name, _)| !self.locals.contains_key(*name))
            .map(|(_, scheme)| scheme);
        self.locals.values().chain(top_level)
    }

    /// Whether any binding's scheme carries class constraints, so that the
    /// binding takes dictionaries after dictionary insertion (M2.3).
    pub fn has_constrained_bindings(&self) -> bool {
        self.visible_schemes()
            .any(|scheme| !scheme.constraints.is_empty())
    }

    /// The head and the instantiated context of the instance whose head
    /// matches the single argument of `constraint`, or `None` when no
    /// instance of its class (built-ins included) matches. `Show`, `Eq`
    /// and `Ord` also match every tuple and non-empty record
    /// structurally: the head is the argument itself and the context is
    /// the same class at each of its `structural_parts`.
    pub fn matching_instance(&self, constraint: &Constraint) -> Option<(Type, Vec<Constraint>)> {
        let [arg] = constraint.args.as_slice() else {
            return None;
        };
        let class = constraint.class.as_str();
        let structural_class = class == SHOW_CLASS || class == "Eq" || class == "Ord";
        let structural = structural_parts(arg).filter(|_| structural_class);
        if let Some(parts) = structural {
            let context = parts
                .into_iter()
                .map(|part| Constraint {
                    class: constraint.class.clone(),
                    args: vec![part],
                })
                .collect();
            return Some((arg.clone(), context));
        }
        let instances = self.instances.get(&constraint.class)?;
        instances.iter().find_map(|instance| {
            let bound = match_instance_head(&instance.head, arg)?;
            let context = instance
                .context
                .iter()
                .map(|given| apply_subst_constraint(&bound, given))
                .collect();
            Some((instance.head.clone(), context))
        })
    }

    /// Bind a top-level (or REPL-persisted) variable to a type scheme,
    /// replacing any local binding of the same name.
    pub fn bind(&mut self, name: String, scheme: TypeScheme) {
        self.advance_past_scheme(&scheme);
        if self.locals.contains_key(&name) {
            Rc::make_mut(&mut self.locals).remove(&name);
        }
        self.note_top_level_vars(&scheme);
        Rc::make_mut(&mut self.bindings).insert(name, scheme);
    }

    /// Add every type variable of `scheme` to `top_level_vars` and its free
    /// ones to `top_level_free`, copying a shared set only when it gains a
    /// variable. A replaced binding leaves stale entries, which keep both
    /// sets supersets.
    fn note_top_level_vars(&mut self, scheme: &TypeScheme) {
        visit_scheme_vars(scheme, &mut |var: &TypeVar| {
            if !self.top_level_vars.contains(var) {
                Rc::make_mut(&mut self.top_level_vars).insert(var.clone());
            }
            if !scheme.vars.contains(var) && !self.top_level_free.contains(var) {
                Rc::make_mut(&mut self.top_level_free).insert(var.clone());
            }
        });
    }

    /// Recompute `top_level_vars` and `top_level_free` exactly from
    /// `bindings`, after a substitution rewrote some top-level scheme.
    fn recompute_top_level_vars(&mut self) {
        let mut vars = HashSet::new();
        let mut free = HashSet::new();
        for scheme in self.bindings.values() {
            visit_scheme_vars(scheme, &mut |var: &TypeVar| {
                vars.insert(var.clone());
            });
            add_free_vars(scheme, &mut free);
        }
        self.top_level_vars = Rc::new(vars);
        self.top_level_free = Rc::new(free);
    }

    /// Bind a variable local to the expression being inferred. Only
    /// `locals` is copied when shared, never the top-level `bindings`.
    fn bind_local(&mut self, name: String, scheme: TypeScheme) {
        self.advance_past_scheme(&scheme);
        Rc::make_mut(&mut self.locals).insert(name, scheme);
    }

    /// Advance the counter past every type variable of the type of
    /// `scheme`: a scheme built by another environment may mention
    /// variables this counter has not issued yet; never issue them afresh.
    fn advance_past_scheme(&mut self, scheme: &TypeScheme) {
        for var in free_type_vars(&scheme.ty) {
            self.advance_past(&var);
        }
    }

    /// Extend environment with a monomorphic local binding
    #[must_use]
    pub fn extend(&self, name: String, ty: Type) -> Self {
        let mut new_env = self.clone();
        new_env.bind_local(name, TypeScheme::mono(ty));
        new_env
    }

    /// Instantiate a type scheme by replacing quantified variables with fresh
    /// ones; its constraints are instantiated alike and become wanted.
    fn instantiate(&mut self, scheme: &TypeScheme) -> Type {
        self.instantiate_with_args(scheme).0
    }

    /// Like `instantiate`, but also returns the fresh type variables used,
    /// in `TypeScheme::vars` order. Each constraint of the scheme is
    /// instantiated with the same variables and pushed as wanted.
    fn instantiate_with_args(&mut self, scheme: &TypeScheme) -> (Type, Vec<Type>) {
        let args: Vec<Type> = scheme.vars.iter().map(|_| self.fresh_var()).collect();
        let subst: Substitution = scheme
            .vars
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        for constraint in &scheme.constraints {
            self.want(apply_subst_constraint(&subst, constraint));
        }
        (apply_subst(&subst, &scheme.ty), args)
    }

    /// Generalize a type by quantifying free type variables
    pub fn generalize(&self, ty: &Type) -> TypeScheme {
        generalize_with(ty, &self.free_vars())
    }

    /// Generalize `ty` at a `let`, together with the constraints `wanted`
    /// collected while inferring the bound value, whose substitution is `subst`.
    ///
    /// After context reduction, a constraint mentioning a type variable free
    /// in the environment stays wanted for the enclosing scope, one whose
    /// variables are all quantified joins the scheme, and any other one is
    /// ambiguous (Haskell 98: no defaulting).
    fn generalize_constrained(
        &self,
        ty: &Type,
        wanted: Vec<Constraint>,
        subst: &Substitution,
    ) -> Result<TypeScheme, TypeError> {
        // The free variables of the environment are computed once and shared
        // by the quantification and the constraint split below.
        let free_in_env = self.free_vars();
        let mut scheme = generalize_with(ty, &free_in_env);
        for constraint in self.reduce_constraints(wanted, subst)? {
            let vars = constraint_vars(&constraint);
            if vars.iter().any(|var| free_in_env.contains(var)) {
                self.want(constraint);
            } else if vars.iter().all(|var| scheme.vars.contains(var)) {
                scheme.constraints.push(constraint);
            } else {
                return Err(TypeError::AmbiguousConstraint(constraint.to_string()));
            }
        }
        scheme.constraints.sort_by_cached_key(ToString::to_string);
        Ok(scheme)
    }

    /// Context reduction (Haskell 98): apply `subst` to each wanted
    /// constraint and keep it (deduplicated) when every argument has a
    /// type-variable head. Otherwise replace it by the context of the
    /// instance whose head matches, and reduce those constraints in turn.
    ///
    /// Returns `NoInstance` for an argument with a type-constructor head and
    /// no matching instance. Reduction terminates because a Haskell 98
    /// instance context only constrains variables of the instance head.
    fn reduce_constraints(
        &self,
        wanted: Vec<Constraint>,
        subst: &Substitution,
    ) -> Result<Vec<Constraint>, TypeError> {
        let mut pending: Vec<Constraint> = wanted
            .into_iter()
            .rev()
            .map(|constraint| apply_subst_constraint(subst, &constraint))
            .collect();
        let mut residual: Vec<Constraint> = Vec::new();
        while let Some(constraint) = pending.pop() {
            if constraint.args.iter().all(has_var_head) {
                if !residual.contains(&constraint) {
                    residual.push(constraint);
                }
            } else {
                let Some(context) = self.instance_context(&constraint) else {
                    return Err(TypeError::NoInstance(constraint.to_string()));
                };
                pending.extend(context.into_iter().rev());
            }
        }
        Ok(residual)
    }

    /// The context of the instance whose head matches the single argument
    /// of `constraint`, instantiated at that argument, or `None` when no
    /// instance matches.
    fn instance_context(&self, constraint: &Constraint) -> Option<Vec<Constraint>> {
        self.matching_instance(constraint)
            .map(|(_, context)| context)
    }

    /// `constraints` closed under superclasses: each `C t` also yields
    /// `S t` for every transitive superclass `S` of `C` (from
    /// `ClassInfo::superclasses`), deduplicated. The result order is
    /// unspecified; callers only test membership.
    fn superclass_closure(&self, constraints: &[Constraint]) -> Vec<Constraint> {
        let mut closed: Vec<Constraint> = Vec::new();
        let mut pending: Vec<Constraint> = constraints.to_vec();
        while let Some(constraint) = pending.pop() {
            if closed.contains(&constraint) {
                continue;
            }
            if let Some(info) = self.class_info(&constraint.class) {
                for superclass in &info.superclasses {
                    pending.push(Constraint {
                        class: superclass.clone(),
                        args: constraint.args.clone(),
                    });
                }
            }
            closed.push(constraint);
        }
        closed
    }

    /// The superclass path from class `from` up to class `to`: the classes
    /// whose `$super_` fields are projected in order, starting with a
    /// direct superclass of `from` and ending with `to`. Breadth-first over
    /// `ClassInfo::superclasses` in declaration order, so a shortest path
    /// wins. `None` when `to` is not a transitive superclass of `from`.
    pub(crate) fn superclass_path(&self, from: &str, to: &str) -> Option<Vec<String>> {
        let mut frontier: Vec<(String, Vec<String>)> = vec![(from.to_string(), Vec::new())];
        let mut seen: HashSet<String> = HashSet::from([from.to_string()]);
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for (class, path) in frontier {
                let Some(info) = self.class_info(&class) else {
                    continue;
                };
                for superclass in &info.superclasses {
                    let mut extended = path.clone();
                    extended.push(superclass.clone());
                    if superclass == to {
                        return Some(extended);
                    }
                    if seen.insert(superclass.clone()) {
                        next.push((superclass.clone(), extended));
                    }
                }
            }
            frontier = next;
        }
        None
    }

    /// Record `constraint` as wanted in the shared accumulator.
    fn want(&self, constraint: Constraint) {
        self.wanted.borrow_mut().push(constraint);
    }

    /// Current length of the shared accumulator, for `take_wanted_since`.
    fn wanted_mark(&self) -> usize {
        self.wanted.borrow().len()
    }

    /// Remove and return the wanted constraints recorded after `mark`.
    fn take_wanted_since(&self, mark: usize) -> Vec<Constraint> {
        let mut wanted = self.wanted.borrow_mut();
        let start = mark.min(wanted.len());
        wanted.split_off(start)
    }

    /// Get free type variables in the environment, including those of scheme
    /// constraints, minus each scheme's quantified variables. Builds one set;
    /// a local shadows its top-level namesake. The top-level table is only
    /// scanned when `top_level_free` (a superset) says some scheme is open.
    fn free_vars(&self) -> HashSet<TypeVar> {
        let mut free = HashSet::new();
        for scheme in self.locals.values() {
            add_free_vars(scheme, &mut free);
        }
        if !self.top_level_free.is_empty() {
            let unshadowed = self
                .bindings
                .iter()
                .filter(|(name, _)| !self.locals.contains_key(*name));
            for (_, scheme) in unshadowed {
                add_free_vars(scheme, &mut free);
            }
        }
        free
    }

    /// Define a type alias
    pub fn define_type_alias(&mut self, name: String, ty: Type) {
        Rc::make_mut(&mut self.type_aliases).insert(name, ty);
    }

    /// Resolve a type alias by name
    pub fn resolve_type_alias(&self, name: &str) -> Option<Type> {
        self.type_aliases.get(name).cloned()
    }

    /// Register a constructor for a sum type
    pub fn register_constructor(&mut self, constructor_name: String, info: ConstructorInfo) {
        Rc::make_mut(&mut self.constructors).insert(constructor_name, info);
    }

    /// Constructors of the sum type `type_name` with their arities, sorted by name.
    pub(crate) fn constructors_of(&self, type_name: &str) -> Vec<(String, usize)> {
        let mut ctors: Vec<(String, usize)> = self
            .constructors
            .iter()
            .filter(|(_, info)| info.sum_type_name == type_name)
            .map(|(name, info)| (name.clone(), info.payload_types.len()))
            .collect();
        ctors.sort();
        ctors
    }

    /// Look up constructor information
    pub fn lookup_constructor(&self, name: &str) -> Option<&ConstructorInfo> {
        self.constructors.get(name)
    }

    /// Record the parameter kinds of the data type `name`.
    pub fn define_data_kinds(&mut self, name: String, kinds: Vec<parlang_core::Kind>) {
        Rc::make_mut(&mut self.data_kinds).insert(name, kinds);
    }

    /// Parameter kinds of the declared data type `name`, if any.
    pub fn data_kinds(&self, name: &str) -> Option<&[parlang_core::Kind]> {
        self.data_kinds.get(name).map(Vec::as_slice)
    }

    /// Number of type parameters of the declared data type `name`, if any.
    pub fn data_arity(&self, name: &str) -> Option<usize> {
        self.data_kinds.get(name).map(Vec::len)
    }
}

impl Default for TypeEnv {
    fn default() -> Self {
        Self::new()
    }
}

/// Substitution map from type variables to types
pub(crate) type Substitution = HashMap<TypeVar, Type>;

/// Name of the built-in `Ordering` type, the result type of `compare`.
const ORDERING: &str = "Ordering";

/// Constructors of the built-in `Ordering` type, in declaration order.
const ORDERING_CONSTRUCTORS: [&str; 3] = ["LT", "EQ", "GT"];

/// The built-in type `Ordering`.
fn ordering_type() -> Type {
    Type::SumType(ORDERING.to_string(), Vec::new())
}

/// The constructors `LT`, `EQ` and `GT` of the built-in `Ordering` type,
/// seeded into every new `TypeEnv` like those of a `data` declaration.
fn builtin_constructors() -> HashMap<String, ConstructorInfo> {
    ORDERING_CONSTRUCTORS
        .into_iter()
        .map(|name| {
            let info = ConstructorInfo {
                type_params: Vec::new(),
                payload_types: Vec::new(),
                sum_type_name: ORDERING.to_string(),
            };
            (name.to_string(), info)
        })
        .collect()
}

/// Reject a user declaration of the type `name` with `constructors` that
/// redefines the built-in `Ordering` type or one of its constructors.
fn check_not_builtin_type(
    name: &str,
    constructors: &[(String, Vec<crate::ast::TypeAnnotation>)],
) -> Result<(), TypeError> {
    if name == ORDERING {
        return Err(TypeError::DuplicateTypeName(name.to_string()));
    }
    if let Some((ctor, _)) = constructors
        .iter()
        .find(|(ctor, _)| ORDERING_CONSTRUCTORS.contains(&ctor.as_str()))
    {
        return Err(TypeError::DuplicateConstructor(ctor.clone()));
    }
    Ok(())
}

/// One instance per head in `heads`, each with an empty context.
fn nullary_instances(heads: Vec<Type>) -> Vec<InstanceInfo> {
    heads
        .into_iter()
        .map(|head| InstanceInfo {
            head,
            context: Vec::new(),
        })
        .collect()
}

/// Built-in class instances, each with a nullary head and an empty
/// context: `Eq` for `Int`, `Bool`, `Char`, `Float`, `Ordering` and
/// `Unit`, `Ord` for `Int`, `Char`, `Float`, `Ordering` and `Unit` (the
/// `Ordering` dictionaries compare constructor indexes, and every two
/// units are equal), and `Show` for `Int`, `Float`, `Char`, `Bool`,
/// `Ordering` and `Unit`. Tuples and non-empty records get `Eq`, `Ord`
/// and `Show` structurally (see `TypeEnv::matching_instance`).
fn builtin_instances() -> HashMap<String, Vec<InstanceInfo>> {
    HashMap::from([
        (
            "Eq".to_string(),
            nullary_instances(vec![
                Type::Int,
                Type::Bool,
                Type::Char,
                Type::Float,
                ordering_type(),
                Type::Unit,
            ]),
        ),
        (
            "Ord".to_string(),
            nullary_instances(vec![
                Type::Int,
                Type::Char,
                Type::Float,
                ordering_type(),
                Type::Unit,
            ]),
        ),
        (
            SHOW_CLASS.to_string(),
            nullary_instances(vec![
                Type::Int,
                Type::Float,
                Type::Char,
                Type::Bool,
                ordering_type(),
                Type::Unit,
            ]),
        ),
    ])
}

/// The scheme of a method of `class` whose signature resolved to `ty`:
/// quantify `param` first, then every other free variable of `ty` in order,
/// under the single constraint `class param`.
fn class_method_scheme(class: &str, param: &TypeVar, ty: Type) -> TypeScheme {
    let mut others: Vec<TypeVar> = free_type_vars(&ty)
        .into_iter()
        .filter(|var| var != param)
        .collect();
    others.sort();
    let mut vars = vec![param.clone()];
    vars.extend(others);
    let mut scheme = TypeScheme::poly(vars, ty);
    scheme.constraints.push(Constraint {
        class: class.to_string(),
        args: vec![Type::Var(param.clone())],
    });
    scheme
}

/// One built-in class `class` over the parameter `a` of kind `*`, with the
/// direct `superclasses` and the single method `method : a -> a -> result`.
fn builtin_class(
    class: &str,
    superclasses: &[&str],
    method: &str,
    result: Type,
) -> (ClassInfo, MethodInfo) {
    let param = TypeVar(0);
    let var = Type::Var(param.clone());
    let ty = Type::Fun(
        Box::new(var.clone()),
        Box::new(Type::Fun(Box::new(var), Box::new(result))),
    );
    let scheme = class_method_scheme(class, &param, ty);
    let info = ClassInfo {
        param: "a".to_string(),
        param_kind: parlang_core::Kind::Star,
        methods: vec![(method.to_string(), scheme.clone())],
        superclasses: superclasses
            .iter()
            .map(|name| (*name).to_string())
            .collect(),
    };
    let method_info = MethodInfo {
        class: class.to_string(),
        scheme,
    };
    (info, method_info)
}

/// The built-in classes `Eq a` with `eq : forall a. Eq a => a -> a -> Bool`,
/// `Eq a => Ord a` with `compare : forall a. Ord a => a -> a -> Ordering`
/// and `Show a`, as the class and method tables seeded into every new
/// `TypeEnv`. `Show` starts without methods: `refresh_show_method`
/// installs `show` once the string type of a program is known.
fn builtin_classes() -> (HashMap<String, ClassInfo>, HashMap<String, MethodInfo>) {
    let (eq_class, eq_method) = builtin_class("Eq", &[], "eq", Type::Bool);
    let (ord_class, compare_method) = builtin_class("Ord", &["Eq"], "compare", ordering_type());
    let show_class = ClassInfo {
        param: "a".to_string(),
        param_kind: parlang_core::Kind::Star,
        methods: Vec::new(),
        superclasses: Vec::new(),
    };
    (
        HashMap::from([
            ("Eq".to_string(), eq_class),
            ("Ord".to_string(), ord_class),
            (SHOW_CLASS.to_string(), show_class),
        ]),
        HashMap::from([
            ("eq".to_string(), eq_method),
            (COMPARE_ALIAS.to_string(), compare_method.clone()),
            ("compare".to_string(), compare_method),
        ]),
    )
}

/// Name of the built-in `Show` class.
const SHOW_CLASS: &str = "Show";

/// Name of the built-in `show` method of `Show`.
const SHOW_METHOD: &str = "show";

/// Hidden alias of the built-in `show` method for derived code. No program
/// can write a `$` name, so no binding shadows it. Registered exactly while
/// `show` is the built-in method.
pub(crate) const SHOW_ALIAS: &str = "$show";

/// Hidden alias of the built-in `compare` method for derived code.
pub(crate) const COMPARE_ALIAS: &str = "$compare";

/// The dictionary field of the method named `name`: the real method for a
/// hidden alias, `name` itself otherwise.
pub(crate) fn method_field(name: &str) -> &str {
    match name {
        SHOW_ALIAS => SHOW_METHOD,
        COMPARE_ALIAS => "compare",
        other => other,
    }
}

/// The scheme `forall a. Show a => a -> string` of the built-in `show`
/// method, at the program's `string` type, class parameter first.
fn show_method_scheme(string: Type) -> TypeScheme {
    let param = TypeVar(0);
    let ty = Type::Fun(Box::new(Type::Var(param.clone())), Box::new(string));
    class_method_scheme(SHOW_CLASS, &param, ty)
}

/// Install, refresh or remove the built-in `show` method of `env` for the
/// string type of its current `strings`. With a string type, `show` is a
/// method `forall a. Show a => a -> string` and the only method of the
/// `Show` class; without one, `show` is no method and using it reports
/// `NoStringType`. A `show` method declared by a user class is left
/// alone. Idempotent, so a REPL session may run it before every input.
/// It also keeps the built-in list instance of `Show` in step with the
/// string type (see `refresh_show_list_instance`).
fn refresh_show_method(env: &mut TypeEnv) {
    let user_show = env
        .methods
        .get(SHOW_METHOD)
        .is_some_and(|info| info.class != SHOW_CLASS);
    let owner = if user_show { None } else { string_owner(env) };
    refresh_show_list_instance(env, owner);
    if user_show {
        Rc::make_mut(&mut env.methods).remove(SHOW_ALIAS);
        return;
    }
    let methods = if let Some(scheme) = env.string_type().map(show_method_scheme) {
        let info = MethodInfo {
            class: SHOW_CLASS.to_string(),
            scheme: scheme.clone(),
        };
        let table = Rc::make_mut(&mut env.methods);
        table.insert(SHOW_ALIAS.to_string(), info.clone());
        table.insert(SHOW_METHOD.to_string(), info);
        vec![(SHOW_METHOD.to_string(), scheme)]
    } else {
        let table = Rc::make_mut(&mut env.methods);
        table.remove(SHOW_METHOD);
        table.remove(SHOW_ALIAS);
        Vec::new()
    };
    if let Some(class) = Rc::make_mut(&mut env.classes).get_mut(SHOW_CLASS) {
        class.methods = methods;
    }
}

/// The owner of the string type of `env` (e.g. `List`), if it has one.
fn string_owner(env: &TypeEnv) -> Option<String> {
    let Type::SumType(owner, _) = env.string_type()? else {
        return None;
    };
    Some(owner)
}

/// The head `Owner a` of the built-in list instance of `Show` for the
/// string type owner `owner`, over the fixed variable `t0`. Instance
/// matching binds it afresh at every use.
fn show_list_head(owner: &str) -> Type {
    Type::SumType(owner.to_string(), vec![Type::Var(TypeVar(0))])
}

/// Keep the built-in instance `Show a => Show (Owner a)` in step with the
/// string type owner `owner`. Nothing changes while the owner is the same.
/// Otherwise the instance seeded for the previous owner is removed, and
/// one is seeded for `owner` unless `owner` is `None` or a `Show`
/// instance overlapping `Owner a` already exists.
fn refresh_show_list_instance(env: &mut TypeEnv, owner: Option<String>) {
    if env.show_list == owner {
        return;
    }
    let previous = env.show_list.take().map(|name| show_list_head(&name));
    let shown = Rc::make_mut(&mut env.instances).get_mut(SHOW_CLASS);
    if let (Some(head), Some(instances)) = (previous, shown) {
        instances.retain(|instance| instance.head != head);
    }
    let Some(owner) = owner else {
        return;
    };
    let head = show_list_head(&owner);
    let instances = Rc::make_mut(&mut env.instances)
        .entry(SHOW_CLASS.to_string())
        .or_default();
    let overlaps = instances.iter().any(|other| {
        match_instance_head(&other.head, &head).is_some()
            || match_instance_head(&head, &other.head).is_some()
    });
    if overlaps {
        return;
    }
    instances.push(InstanceInfo {
        head,
        context: vec![Constraint {
            class: SHOW_CLASS.to_string(),
            args: vec![Type::Var(TypeVar(0))],
        }],
    });
    env.show_list = Some(owner);
}

/// Whether `ty` is headed by a type variable (`t` or an applied `t a`).
fn has_var_head(ty: &Type) -> bool {
    matches!(ty, Type::Var(_) | Type::VarApp(..))
}

/// One-way match of the Haskell 98 instance `head` against `ty`. A base
/// type matches itself. `T a1 .. an` with distinct type variables matches
/// `T t1 .. tn` and binds each `ai` to `ti`. Returns the bindings.
fn match_instance_head(head: &Type, ty: &Type) -> Option<Substitution> {
    match (head, ty) {
        (Type::SumType(name, params), Type::SumType(other, args))
            if name == other && params.len() == args.len() =>
        {
            let mut bound = Substitution::new();
            for (param, arg) in params.iter().zip(args) {
                let Type::Var(var) = param else {
                    return None;
                };
                bound.insert(var.clone(), arg.clone());
            }
            Some(bound)
        }
        _ if head == ty => Some(Substitution::new()),
        _ => None,
    }
}

/// The part types of a tuple (arity >= 2) or non-empty record type: the
/// elements in order, or the field types sorted by field name. They form
/// the contexts of the built-in structural `Show`, `Eq` and `Ord` instances
/// at `ty` and the type arguments of their dictionaries. `None` for any
/// other type.
pub fn structural_parts(ty: &Type) -> Option<Vec<Type>> {
    match ty {
        Type::Tuple(items) if items.len() >= 2 => Some(items.clone()),
        Type::Record(fields) if !fields.is_empty() => {
            let mut sorted: Vec<(&String, &Type)> = fields.iter().collect();
            sorted.sort_unstable_by_key(|(name, _)| *name);
            Some(sorted.into_iter().map(|(_, field)| field.clone()).collect())
        }
        _ => None,
    }
}

/// Free type variables of every argument of `constraint`.
fn constraint_vars(constraint: &Constraint) -> HashSet<TypeVar> {
    constraint.args.iter().flat_map(free_type_vars).collect()
}

/// Apply `subst` to every argument of `constraint`.
pub(crate) fn apply_subst_constraint(subst: &Substitution, constraint: &Constraint) -> Constraint {
    Constraint {
        class: constraint.class.clone(),
        args: constraint
            .args
            .iter()
            .map(|arg| apply_subst(subst, arg))
            .collect(),
    }
}

/// Check the constraints still wanted in `env` once a whole program body or
/// expression has been inferred with substitution `subst`.
///
/// The body is implicitly generalized (as in GHCi): a residual constraint
/// whose type variables all occur free in the resolved `body_ty` is
/// accepted. Any other residual constraint is ambiguous (Haskell 98: no
/// defaulting); with no body, every residual constraint is ambiguous.
/// Returns the accepted residual constraints in reduction order.
fn check_no_residual(
    env: &TypeEnv,
    subst: &Substitution,
    body_ty: Option<&Type>,
) -> Result<Vec<Constraint>, TypeError> {
    let generalizable = body_ty.map(free_type_vars).unwrap_or_default();
    let pending = env.take_wanted_since(0);
    let residual = env.reduce_constraints(pending, subst)?;
    if let Some(constraint) = residual
        .iter()
        .find(|constraint| !constraint_vars(constraint).is_subset(&generalizable))
    {
        return Err(TypeError::AmbiguousConstraint(constraint.to_string()));
    }
    Ok(residual)
}

/// Apply type substitution to a type
///
/// This is a wrapper around `apply_subst_with_visited` that handles the common case
/// of applying a substitution without needing to track visited variables. It prevents
/// infinite recursion when dealing with cyclic type references.
///
/// # Arguments
/// * `subst` - The substitution mapping type variables to types
/// * `ty` - The type to apply the substitution to
///
/// # Returns
/// A new type with all substitutable type variables replaced
pub(crate) fn apply_subst(subst: &Substitution, ty: &Type) -> Type {
    if subst.is_empty() {
        return ty.clone();
    }
    apply_subst_with_visited(subst, ty, &mut HashSet::new())
}

/// Apply substitution to a type with cycle detection
fn apply_subst_with_visited(
    subst: &Substitution,
    ty: &Type,
    visited: &mut HashSet<TypeVar>,
) -> Type {
    match ty {
        Type::Int | Type::Bool | Type::Char | Type::Float | Type::Unit => ty.clone(),
        Type::Var(v) => {
            if visited.contains(v) {
                // Cycle detected, return the variable as-is
                return ty.clone();
            }
            if let Some(t) = subst.get(v) {
                visited.insert(v.clone());
                let result = apply_subst_with_visited(subst, t, visited);
                visited.remove(v);
                result
            } else {
                ty.clone()
            }
        }
        Type::Fun(arg, ret) => Type::Fun(
            Box::new(apply_subst_with_visited(subst, arg, visited)),
            Box::new(apply_subst_with_visited(subst, ret, visited)),
        ),
        Type::Record(fields) => {
            let mut new_fields = HashMap::new();
            for (name, ty) in fields {
                new_fields.insert(name.clone(), apply_subst_with_visited(subst, ty, visited));
            }
            Type::Record(new_fields)
        }
        Type::SumType(name, args) => {
            let new_args = args
                .iter()
                .map(|arg| apply_subst_with_visited(subst, arg, visited))
                .collect();
            Type::SumType(name.clone(), new_args)
        }
        Type::VarApp(var, args) => subst_var_app(subst, var, args, visited),
        Type::Tuple(elements) => Type::Tuple(
            elements
                .iter()
                .map(|elem| apply_subst_with_visited(subst, elem, visited))
                .collect(),
        ),
    }
}

/// Substitute inside the applied type variable `var args`, re-flattening the
/// result when `var` is bound to a data type or another applied variable.
fn subst_var_app(
    subst: &Substitution,
    var: &TypeVar,
    args: &[Type],
    visited: &mut HashSet<TypeVar>,
) -> Type {
    let new_args: Vec<Type> = args
        .iter()
        .map(|arg| apply_subst_with_visited(subst, arg, visited))
        .collect();
    // Kinding invariant: applied variables come from kind-checked annotations
    // and payloads, and unification binds an applied variable's head only in
    // `unify_var_app`, to a type constructor. Any other binding would be
    // ill-kinded, so it is kept unsubstituted instead of dropping arguments.
    match apply_subst_with_visited(subst, &Type::Var(var.clone()), visited) {
        Type::Var(head) => Type::VarApp(head, new_args),
        Type::VarApp(head, mut prefix) => {
            prefix.extend(new_args);
            Type::VarApp(head, prefix)
        }
        Type::SumType(name, mut prefix) => {
            prefix.extend(new_args);
            Type::SumType(name, prefix)
        }
        _ => Type::VarApp(var.clone(), new_args),
    }
}

/// Generalize `ty` over its free type variables that are not in
/// `free_in_env`, quantified in sorted order.
fn generalize_with(ty: &Type, free_in_env: &HashSet<TypeVar>) -> TypeScheme {
    let free_in_type = free_type_vars(ty);
    let mut quantified: Vec<TypeVar> = free_in_type.difference(free_in_env).cloned().collect();
    quantified.sort();
    TypeScheme::poly(quantified, ty.clone())
}

/// Call `visit` on every type-variable occurrence in `ty`, the head of each
/// applied variable included (the variables `free_type_vars` collects),
/// without allocating.
fn visit_type_vars(ty: &Type, visit: &mut impl FnMut(&TypeVar)) {
    match ty {
        Type::Int | Type::Bool | Type::Char | Type::Float | Type::Unit => {}
        Type::Var(var) => visit(var),
        Type::Fun(arg, ret) => {
            visit_type_vars(arg, visit);
            visit_type_vars(ret, visit);
        }
        Type::Record(fields) => {
            for field in fields.values() {
                visit_type_vars(field, visit);
            }
        }
        Type::SumType(_, args) | Type::Tuple(args) => {
            for arg in args {
                visit_type_vars(arg, visit);
            }
        }
        Type::VarApp(var, args) => {
            visit(var);
            for arg in args {
                visit_type_vars(arg, visit);
            }
        }
    }
}

/// Call `visit` on every type-variable occurrence of `scheme`: its type and
/// its constraint arguments, quantified variables included.
fn visit_scheme_vars(scheme: &TypeScheme, visit: &mut impl FnMut(&TypeVar)) {
    visit_type_vars(&scheme.ty, visit);
    for arg in scheme
        .constraints
        .iter()
        .flat_map(|constraint| &constraint.args)
    {
        visit_type_vars(arg, visit);
    }
}

/// Add the free type variables of `scheme` (its type and constraint
/// arguments, minus its quantified variables) to `free`.
fn add_free_vars(scheme: &TypeScheme, free: &mut HashSet<TypeVar>) {
    visit_scheme_vars(scheme, &mut |var: &TypeVar| {
        if !scheme.vars.contains(var) {
            free.insert(var.clone());
        }
    });
}

/// Whether `scheme` mentions any variable bound by `subst`, quantified ones
/// included. `apply_subst` rebuilds a scheme that mentions none unchanged.
fn scheme_mentions_any(scheme: &TypeScheme, subst: &Substitution) -> bool {
    let mut found = false;
    visit_scheme_vars(scheme, &mut |var: &TypeVar| {
        found |= subst.contains_key(var);
    });
    found
}

/// Whether `subst` binds any variable of `vars`, iterating the smaller.
fn subst_binds_any(subst: &Substitution, vars: &HashSet<TypeVar>) -> bool {
    if vars.len() < subst.len() {
        vars.iter().any(|var| subst.contains_key(var))
    } else {
        subst.keys().any(|var| vars.contains(var))
    }
}

/// Get free type variables in a type
///
/// A type variable is "free" if it appears in the type but is not bound by any
/// quantifier. This function recursively traverses a type and collects all free
/// type variables.
///
/// # Arguments
/// * `ty` - The type to analyze
///
/// # Returns
/// A set of all free type variables in the type
///
/// # Example
/// - For `Int -> Int`: returns `{}`
/// - For `t0 -> t1`: returns `{t0, t1}`
/// - For `{ age: t0 }`: returns `{t0}`
fn free_type_vars(ty: &Type) -> HashSet<TypeVar> {
    match ty {
        Type::Int | Type::Bool | Type::Char | Type::Float | Type::Unit => HashSet::new(),
        Type::Var(v) => {
            let mut set = HashSet::new();
            set.insert(v.clone());
            set
        }
        Type::Fun(arg, ret) => {
            let mut set = free_type_vars(arg);
            set.extend(free_type_vars(ret));
            set
        }
        Type::Record(fields) => {
            let mut set = HashSet::new();
            for ty in fields.values() {
                set.extend(free_type_vars(ty));
            }
            set
        }
        Type::SumType(_name, args) => {
            let mut set = HashSet::new();
            for arg in args {
                set.extend(free_type_vars(arg));
            }
            set
        }
        Type::VarApp(var, args) => {
            let mut set = HashSet::new();
            set.insert(var.clone());
            for arg in args {
                set.extend(free_type_vars(arg));
            }
            set
        }
        Type::Tuple(elements) => {
            let mut set = HashSet::new();
            for elem in elements {
                set.extend(free_type_vars(elem));
            }
            set
        }
    }
}

/// Convert `TypeAnnotation` to Type
/// This is used when processing sum type definitions
fn type_annotation_to_type(
    annotation: &crate::ast::TypeAnnotation,
    type_param_map: &HashMap<String, Type>,
    env: &mut TypeEnv,
) -> Type {
    match annotation {
        crate::ast::TypeAnnotation::Concrete(name) => {
            match name.as_str() {
                "Int" => Type::Int,
                "Bool" => Type::Bool,
                "Char" => Type::Char,
                "Float" => Type::Float,
                "()" => Type::Unit,
                _ => {
                    // User-defined sum type (not a built-in primitive)
                    // Treat as a sum type with no arguments
                    Type::SumType(name.clone(), vec![])
                }
            }
        }
        crate::ast::TypeAnnotation::Var(name) => {
            // Look up the type variable in the parameter map
            type_param_map.get(name).cloned().unwrap_or_else(|| {
                // Type parameter not found in map - generate a fresh variable
                // This handles the case where a type parameter is used but not declared
                env.fresh_var()
            })
        }
        crate::ast::TypeAnnotation::Fun(arg, ret) => Type::Fun(
            Box::new(type_annotation_to_type(arg, type_param_map, env)),
            Box::new(type_annotation_to_type(ret, type_param_map, env)),
        ),
        crate::ast::TypeAnnotation::App(name, args) => {
            let arg_types: Vec<Type> = args
                .iter()
                .map(|arg| type_annotation_to_type(arg, type_param_map, env))
                .collect();
            Type::SumType(name.clone(), arg_types)
        }
        crate::ast::TypeAnnotation::VarApp(name, args) => {
            let head = type_param_map
                .get(name)
                .cloned()
                .unwrap_or_else(|| env.fresh_var());
            let arg_types: Vec<Type> = args
                .iter()
                .map(|arg| type_annotation_to_type(arg, type_param_map, env))
                .collect();
            // Parameter-map heads are type variables, so the fallback is unused.
            crate::types::apply_type_args(head.clone(), arg_types).unwrap_or(head)
        }
    }
}

/// Type checking errors
#[derive(Debug, Clone, PartialEq)]
pub enum TypeError {
    UnboundVariable(String),
    UnificationError(Box<Type>, Box<Type>),
    OccursCheckFailed(TypeVar, Type),
    RecursionRequiresAnnotation,
    /// Field not found in record type: field name, available fields
    FieldNotFound(String, Vec<String>),
    /// Expected record type but got something else
    RecordExpected(String),
    /// Record type field mismatch during unification
    RecordFieldMismatch,
    /// Constructor applied with wrong number of arguments: constructor name, expected, actual
    ConstructorArityMismatch(String, usize, usize),
    /// A cycle was found while resolving top-level type aliases.
    TypeAliasCycle(Vec<String>),
    /// A top-level data type or type alias was declared more than once.
    DuplicateTypeName(String),
    /// A top-level constructor name was declared more than once.
    DuplicateConstructor(String),
    /// Tuple projection index was out of range: (index, arity).
    TupleIndexOutOfBounds(usize, usize),
    /// Expected a tuple type but got something else.
    TupleExpected(String),
    /// A constructor was used without any `data` declaration defining it.
    UnknownConstructor(String),
    /// A type constructor applied to the wrong number of type arguments:
    /// type name, expected, actual (expected is 0 for base types).
    TypeConstructorArityMismatch(String, usize, usize),
    /// A type alias was applied to type arguments in a data constructor
    /// payload; aliases take no parameters, so only bare uses expand.
    TypeAliasInDataPayload(String),
    /// A type whose kind does not fit its position: type, expected kind,
    /// found kind (e.g. `Int` where `* -> *` is expected).
    KindMismatch(String, String, String),
    /// A `match` whose arms do not cover every value; `missing` holds witness patterns.
    NonExhaustiveMatch {
        missing: Vec<String>,
    },
    /// No instance matches a class constraint whose type has a type
    /// constructor head; the payload renders it, e.g. `Eq (List Int)`.
    NoInstance(String),
    /// A constraint mentions a type variable that is neither generalized nor
    /// fixed by the environment (Haskell 98: no defaulting).
    AmbiguousConstraint(String),
    /// A class name declared twice (the built-in `Eq` included).
    DuplicateClass(String),
    /// A method name already declared by a class (the built-in `eq` included).
    DuplicateMethod(String),
    /// A method signature that does not mention its class parameter (Haskell 98).
    MethodSignatureMissingClassParam {
        class: String,
        method: String,
    },
    /// An instance or instance context naming an undeclared class.
    UnknownClass(String),
    /// An instance head that is not a base type or a data type applied to
    /// distinct type variables (Haskell 98); the payload renders the instance.
    InvalidInstanceHead(String),
    /// An instance head naming a type alias (Haskell 98).
    TypeSynonymInstance(String),
    /// An instance overlapping an earlier instance of the same class.
    DuplicateInstance(String),
    /// An instance context constraint on a variable absent from the head.
    InvalidInstanceContext(String),
    /// A superclass constraint on a variable other than the class
    /// parameter, or a superclass listed twice; the payload renders it.
    InvalidSuperclassContext(String),
    /// An instance method its class does not declare.
    UnknownInstanceMethod {
        instance: String,
        method: String,
    },
    /// An instance defining one method more than once.
    DuplicateInstanceMethod {
        instance: String,
        method: String,
    },
    /// An instance missing a method of its class (no default methods).
    MissingInstanceMethod {
        instance: String,
        method: String,
    },
    /// An instance method less polymorphic than its class signature.
    InstanceMethodTooSpecific {
        instance: String,
        method: String,
    },
    /// An `import` reached the type checker; the module loader links imports
    /// away before type checking.
    UnresolvedImport(String),
    /// The built-in `show` was used, but no data type with one type
    /// parameter owns both string constructors `cons` and `nil`.
    NoStringType {
        cons: String,
        nil: String,
    },
    /// A `deriving` clause that cannot be honoured: the class (the whole
    /// list for a kind error), the data type and why.
    CannotDerive {
        class: String,
        ty: String,
        reason: String,
    },
    /// A data constructor payload mentions a type variable that is not a
    /// parameter of its declaration: the variable and the data type.
    UndeclaredTypeVariable {
        var: String,
        data: String,
    },
}

impl fmt::Display for TypeError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            TypeError::UnboundVariable(name) => {
                write!(f, "Unbound variable: {name}")
            }
            TypeError::UnificationError(t1, t2) => {
                write!(f, "Cannot unify types: {t1} and {t2}")
            }
            TypeError::OccursCheckFailed(var, ty) => {
                write!(f, "Occurs check failed: t{} occurs in {ty}", var.0)
            }
            TypeError::RecursionRequiresAnnotation => {
                write!(f, "Recursive functions require type annotations")
            }
            TypeError::FieldNotFound(field, available) => {
                write!(
                    f,
                    "Field '{field}' not found. Available fields: {available:?}"
                )
            }
            TypeError::RecordExpected(got) => {
                write!(f, "Expected record type, got {got}")
            }
            TypeError::RecordFieldMismatch => {
                write!(f, "Record types have different fields")
            }
            TypeError::ConstructorArityMismatch(name, expected, actual) => {
                write!(
                    f,
                    "Constructor '{name}' expects {expected} arguments, but got {actual}"
                )
            }
            TypeError::TypeAliasCycle(names) => {
                write!(f, "Type alias cycle detected: {}", names.join(" -> "))
            }
            TypeError::DuplicateTypeName(name) => {
                write!(f, "Duplicate type name: {name}")
            }
            TypeError::DuplicateConstructor(name) => {
                write!(f, "Duplicate constructor: {name}")
            }
            TypeError::TupleIndexOutOfBounds(index, arity) => {
                write!(
                    f,
                    "Tuple index {index} out of bounds for tuple of arity {arity}"
                )
            }
            TypeError::TupleExpected(got) => {
                write!(f, "Expected tuple type, got {got}")
            }
            TypeError::UnknownConstructor(name) => {
                write!(f, "Unknown constructor: {name}")
            }
            TypeError::NonExhaustiveMatch { missing } => {
                write!(f, "Non-exhaustive match: missing {}", missing.join(", "))
            }
            TypeError::TypeConstructorArityMismatch(name, expected, actual) => {
                write!(
                    f,
                    "Type constructor '{name}' expects {expected} type arguments, but got {actual}"
                )
            }
            TypeError::TypeAliasInDataPayload(name) => {
                write!(f, "Type alias cannot be applied in a data payload: {name}")
            }
            TypeError::KindMismatch(ty, expected, found) => {
                write!(
                    f,
                    "Kind mismatch for {ty}: expected kind {expected}, found {found}"
                )
            }
            TypeError::UnresolvedImport(path) => write!(
                f,
                "unresolved import \"{path}\": imports are linked by the module loader before type checking"
            ),
            TypeError::NoStringType { cons, nil } => write!(
                f,
                "show needs a string type: no data type with one type parameter has the constructors {cons} and {nil}"
            ),
            TypeError::NoInstance(_)
            | TypeError::AmbiguousConstraint(_)
            | TypeError::DuplicateClass(_)
            | TypeError::DuplicateMethod(_)
            | TypeError::MethodSignatureMissingClassParam { .. }
            | TypeError::UnknownClass(_)
            | TypeError::InvalidInstanceHead(_)
            | TypeError::TypeSynonymInstance(_)
            | TypeError::DuplicateInstance(_)
            | TypeError::InvalidInstanceContext(_)
            | TypeError::InvalidSuperclassContext(_)
            | TypeError::UnknownInstanceMethod { .. }
            | TypeError::DuplicateInstanceMethod { .. }
            | TypeError::MissingInstanceMethod { .. }
            | TypeError::InstanceMethodTooSpecific { .. }
            | TypeError::CannotDerive { .. }
            | TypeError::UndeclaredTypeVariable { .. } => self.fmt_class_error(f),
        }
    }
}

impl TypeError {
    /// Display text of the type-class errors and of
    /// `UndeclaredTypeVariable`, split out of `Display::fmt` to keep that
    /// function short.
    fn fmt_class_error(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            TypeError::NoInstance(constraint) => write!(f, "no instance for {constraint}"),
            TypeError::AmbiguousConstraint(constraint) => {
                write!(f, "ambiguous type variable in constraint {constraint}")
            }
            TypeError::DuplicateClass(name) => write!(f, "Duplicate class: {name}"),
            TypeError::DuplicateMethod(name) => write!(f, "Duplicate class method: {name}"),
            TypeError::MethodSignatureMissingClassParam { class, method } => write!(
                f,
                "Method '{method}' of class {class} does not mention the class parameter"
            ),
            TypeError::UnknownClass(name) => write!(f, "Unknown class: {name}"),
            TypeError::InvalidInstanceHead(instance) => write!(
                f,
                "Invalid instance head in {instance}: expected a type constructor applied to distinct type variables"
            ),
            TypeError::TypeSynonymInstance(instance) => {
                write!(f, "Type synonym in instance head: {instance}")
            }
            TypeError::DuplicateInstance(instance) => write!(f, "Duplicate instance: {instance}"),
            TypeError::InvalidInstanceContext(constraint) => write!(
                f,
                "Instance context {constraint} must constrain a type variable of the instance head"
            ),
            TypeError::InvalidSuperclassContext(constraint) => write!(
                f,
                "Superclass context {constraint} must constrain the class parameter once"
            ),
            TypeError::UnknownInstanceMethod { instance, method } => write!(
                f,
                "Instance {instance} defines '{method}', which is not a method of its class"
            ),
            TypeError::DuplicateInstanceMethod { instance, method } => write!(
                f,
                "Instance {instance} defines method '{method}' more than once"
            ),
            TypeError::MissingInstanceMethod { instance, method } => {
                write!(f, "Instance {instance} does not define method '{method}'")
            }
            TypeError::InstanceMethodTooSpecific { instance, method } => write!(
                f,
                "Method '{method}' of instance {instance} is less polymorphic than its class signature"
            ),
            TypeError::CannotDerive { class, ty, reason } => {
                write!(f, "cannot derive {class} for {ty}: {reason}")
            }
            TypeError::UndeclaredTypeVariable { var, data } => {
                write!(f, "Undeclared type variable {var} in data declaration {data}")
            }
            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for TypeError {}

/// Unification algorithm
fn unify(t1: &Type, t2: &Type) -> Result<Substitution, TypeError> {
    match (t1, t2) {
        (Type::Int, Type::Int)
        | (Type::Bool, Type::Bool)
        | (Type::Char, Type::Char)
        | (Type::Float, Type::Float)
        | (Type::Unit, Type::Unit) => Ok(HashMap::new()),

        (Type::Var(v), t) | (t, Type::Var(v)) => bind_var(v.clone(), t.clone()),

        (Type::Fun(a1, r1), Type::Fun(a2, r2)) => {
            let s1 = unify(a1, a2)?;
            let s2 = if s1.is_empty() {
                unify(r1, r2)?
            } else {
                unify(&apply_subst(&s1, r1), &apply_subst(&s1, r2))?
            };
            Ok(compose_owned(s2, s1))
        }

        (Type::Record(fields1), Type::Record(fields2)) => {
            // Both records must have the same fields
            if fields1.len() != fields2.len() {
                return Err(TypeError::RecordFieldMismatch);
            }

            let mut subst = HashMap::new();

            for (name, ty1) in fields1 {
                match fields2.get(name) {
                    Some(ty2) => {
                        let ty1 = apply_subst(&subst, ty1);
                        let ty2 = apply_subst(&subst, ty2);
                        let s = unify(&ty1, &ty2)?;
                        compose_subst_into(s, &mut subst);
                    }
                    None => {
                        return Err(TypeError::RecordFieldMismatch);
                    }
                }
            }

            Ok(subst)
        }

        (Type::SumType(name1, args1), Type::SumType(name2, args2)) => {
            // Sum types must have the same name and same number of type arguments
            if name1 != name2 || args1.len() != args2.len() {
                return Err(TypeError::UnificationError(
                    Box::new(t1.clone()),
                    Box::new(t2.clone()),
                ));
            }
            unify_pairwise(args1, args2)
        }

        (Type::VarApp(var, args), other) | (other, Type::VarApp(var, args)) => {
            unify_var_app(var, args, other, t1, t2)
        }

        (Type::Tuple(left), Type::Tuple(right)) => {
            if left.len() != right.len() {
                return Err(TypeError::UnificationError(
                    Box::new(t1.clone()),
                    Box::new(t2.clone()),
                ));
            }
            let mut subst = HashMap::new();
            for (left_elem, right_elem) in left.iter().zip(right.iter()) {
                let left_elem = apply_subst(&subst, left_elem);
                let right_elem = apply_subst(&subst, right_elem);
                let s = unify(&left_elem, &right_elem)?;
                compose_subst_into(s, &mut subst);
            }
            Ok(subst)
        }

        _ => Err(TypeError::UnificationError(
            Box::new(t1.clone()),
            Box::new(t2.clone()),
        )),
    }
}

/// Unify two equally long type lists pairwise, threading the substitution.
fn unify_pairwise(left: &[Type], right: &[Type]) -> Result<Substitution, TypeError> {
    let mut subst = HashMap::new();
    for (left_ty, right_ty) in left.iter().zip(right) {
        let s = unify(
            &apply_subst(&subst, left_ty),
            &apply_subst(&subst, right_ty),
        )?;
        compose_subst_into(s, &mut subst);
    }
    Ok(subst)
}

/// Unify the applied type variable `var args` with `other`.
///
/// `other` must be an application with at least as many arguments: `var` is
/// bound to `other` without its last `args.len()` arguments (a partially
/// applied data type or applied variable) and the remaining arguments are
/// unified pairwise. A shorter applied variable on the other side swaps the
/// roles. `t1` and `t2` are the original pair, used for error reporting.
fn unify_var_app(
    var: &TypeVar,
    args: &[Type],
    other: &Type,
    t1: &Type,
    t2: &Type,
) -> Result<Substitution, TypeError> {
    let mismatch = || TypeError::UnificationError(Box::new(t1.clone()), Box::new(t2.clone()));
    let (head, other_args) = match other {
        Type::SumType(name, other_args) => (Type::SumType(name.clone(), vec![]), other_args),
        Type::VarApp(other_var, other_args) => (Type::Var(other_var.clone()), other_args),
        _ => return Err(mismatch()),
    };
    if other_args.len() < args.len() {
        return match other {
            Type::VarApp(other_var, _) => {
                let swapped = Type::VarApp(var.clone(), args.to_vec());
                unify_var_app(other_var, other_args, &swapped, t1, t2)
            }
            _ => Err(mismatch()),
        };
    }
    let (prefix, suffix) = other_args.split_at(other_args.len() - args.len());
    let head = crate::types::apply_type_args(head, prefix.to_vec()).ok_or_else(mismatch)?;
    let bound = bind_var(var.clone(), head)?;
    let left: Vec<Type> = args.iter().map(|arg| apply_subst(&bound, arg)).collect();
    let right: Vec<Type> = suffix.iter().map(|arg| apply_subst(&bound, arg)).collect();
    let rest = unify_pairwise(&left, &right)?;
    Ok(compose_owned(rest, bound))
}

/// Bind a type variable to a type
fn bind_var(var: TypeVar, ty: Type) -> Result<Substitution, TypeError> {
    if let Type::Var(v) = &ty {
        if v == &var {
            return Ok(HashMap::new());
        }
    }

    // Occurs check
    if free_type_vars(&ty).contains(&var) {
        return Err(TypeError::OccursCheckFailed(var, ty));
    }

    let mut subst = HashMap::new();
    subst.insert(var, ty);
    Ok(subst)
}

/// Compose `s1` onto `acc` in place: every binding of `s1`, applied to `s1`,
/// overrides `acc`, and `acc` is never cloned. When `acc` is empty, `s1` is
/// moved in without re-applying it to its own values. Invariant: readers
/// resolve through `apply_subst`, which follows chains, and a key is never
/// re-bound to a different type within one inference, so every later lookup
/// resolves identically.
fn compose_subst_into(s1: Substitution, acc: &mut Substitution) {
    if acc.is_empty() {
        *acc = s1;
        return;
    }
    for (var, ty) in &s1 {
        acc.insert(var.clone(), apply_subst(&s1, ty));
    }
}

/// Compose `later` after `earlier`, consuming both: `earlier` becomes the
/// accumulator of `compose_subst_into`, so neither map is cloned.
fn compose_owned(later: Substitution, mut earlier: Substitution) -> Substitution {
    compose_subst_into(later, &mut earlier);
    earlier
}

/// Apply substitution to type environment. An empty substitution, a local
/// table none of whose schemes mentions a variable of `subst`, and a
/// top-level table none of whose variables (`top_level_vars`) `subst` binds
/// are left untouched, so a shared table is never copied or scanned for
/// nothing.
fn apply_subst_env(subst: &Substitution, env: &mut TypeEnv) {
    if subst.is_empty() {
        return;
    }
    apply_subst_bindings(subst, &mut env.locals);
    if subst_binds_any(subst, &env.top_level_vars) && apply_subst_bindings(subst, &mut env.bindings)
    {
        env.recompute_top_level_vars();
    }
}

/// Apply `subst` to every scheme of `table` that mentions one of its
/// variables; copy-on-write copies a shared `table` only when one does.
/// Returns whether any scheme was rewritten.
fn apply_subst_bindings(subst: &Substitution, table: &mut Rc<HashMap<String, TypeScheme>>) -> bool {
    if !table
        .values()
        .any(|scheme| scheme_mentions_any(scheme, subst))
    {
        return false;
    }
    for scheme in Rc::make_mut(table).values_mut() {
        if scheme_mentions_any(scheme, subst) {
            scheme.ty = apply_subst(subst, &scheme.ty);
            for constraint in &mut scheme.constraints {
                *constraint = apply_subst_constraint(subst, constraint);
            }
        }
    }
    true
}

/// The payload annotation spelling the resolved alias target `ty`, or
/// `None` when no payload annotation can spell it.
fn alias_target_annotation(ty: &Type) -> Option<crate::ast::TypeAnnotation> {
    use crate::ast::TypeAnnotation as Ann;
    match ty {
        Type::Int => Some(Ann::Concrete("Int".to_string())),
        Type::Bool => Some(Ann::Concrete("Bool".to_string())),
        Type::Char => Some(Ann::Concrete("Char".to_string())),
        Type::Float => Some(Ann::Concrete("Float".to_string())),
        Type::Fun(arg, ret) => Some(Ann::Fun(
            Box::new(alias_target_annotation(arg)?),
            Box::new(alias_target_annotation(ret)?),
        )),
        Type::SumType(name, args) if args.is_empty() => Some(Ann::Concrete(name.clone())),
        Type::SumType(name, args) => {
            let fields: Option<Vec<Ann>> = args.iter().map(alias_target_annotation).collect();
            Some(Ann::App(name.clone(), fields?))
        }
        Type::Unit => Some(Ann::Concrete("()".to_string())),
        Type::Var(_) | Type::VarApp(..) | Type::Tuple(_) | Type::Record(_) => None,
    }
}

/// `ann` with every bare type alias name other than `skip` replaced by the
/// annotation of its target in `env`, so a data payload mentions no alias.
///
/// `skip` is the data type being declared, which shadows an alias of the
/// same name. An alias applied to type arguments, or one whose target
/// `alias_target_annotation` cannot spell, is kept for the kind checker to
/// reject.
fn expand_payload_aliases(
    ann: &crate::ast::TypeAnnotation,
    skip: &str,
    env: &TypeEnv,
) -> crate::ast::TypeAnnotation {
    use crate::ast::TypeAnnotation as Ann;
    match ann {
        Ann::Concrete(name) if name == skip => ann.clone(),
        Ann::Concrete(name) => env
            .resolve_type_alias(name)
            .and_then(|target| alias_target_annotation(&target))
            .unwrap_or_else(|| ann.clone()),
        Ann::Fun(arg, ret) => Ann::Fun(
            Box::new(expand_payload_aliases(arg, skip, env)),
            Box::new(expand_payload_aliases(ret, skip, env)),
        ),
        Ann::App(name, args) => Ann::App(
            name.clone(),
            args.iter()
                .map(|arg| expand_payload_aliases(arg, skip, env))
                .collect(),
        ),
        Ann::VarApp(name, args) => Ann::VarApp(
            name.clone(),
            args.iter()
                .map(|arg| expand_payload_aliases(arg, skip, env))
                .collect(),
        ),
        Ann::Var(_) => ann.clone(),
    }
}

/// `constructors` of the data type `skip` with `expand_payload_aliases`
/// applied to every payload field.
fn expand_ctor_aliases(
    constructors: &[(String, Vec<crate::ast::TypeAnnotation>)],
    skip: &str,
    env: &TypeEnv,
) -> Vec<(String, Vec<crate::ast::TypeAnnotation>)> {
    constructors
        .iter()
        .map(|(name, fields)| {
            let expanded: Vec<crate::ast::TypeAnnotation> = fields
                .iter()
                .map(|field| expand_payload_aliases(field, skip, env))
                .collect();
            (name.clone(), expanded)
        })
        .collect()
}

/// `program` with the payload aliases of every `data` declaration expanded
/// by `expand_ctor_aliases`, so kind checking, constructor registration,
/// deriving and elaboration all see alias-free payloads. Nothing is
/// skipped: a top-level data name is its own alias in `env`.
fn expand_program_payload_aliases(program: &Program, env: &TypeEnv) -> Program {
    let mut expanded = program.clone();
    for decl in &mut expanded.decls {
        if let Decl::Data { constructors, .. } = decl {
            *constructors = expand_ctor_aliases(constructors, "", env);
        }
    }
    expanded
}

/// Convert a `TypeExpr` to a Type, resolving any aliases
fn resolve_type_expr(ty_expr: &crate::ast::TypeExpr, env: &TypeEnv) -> Result<Type, TypeError> {
    match ty_expr {
        crate::ast::TypeExpr::Int => Ok(Type::Int),
        crate::ast::TypeExpr::Bool => Ok(Type::Bool),
        crate::ast::TypeExpr::Fun(arg, ret) => {
            let arg_ty = resolve_type_expr(arg, env)?;
            let ret_ty = resolve_type_expr(ret, env)?;
            Ok(Type::Fun(Box::new(arg_ty), Box::new(ret_ty)))
        }
        crate::ast::TypeExpr::Alias(name) => env
            .resolve_type_alias(name)
            .ok_or_else(|| TypeError::UnboundVariable(name.clone())),
    }
}

fn resolve_program_type_alias(
    name: &str,
    aliases: &HashMap<String, crate::ast::TypeExpr>,
    env: &TypeEnv,
    chain: &mut Vec<String>,
) -> Result<Type, TypeError> {
    if let Some(cycle_start) = chain.iter().position(|current| current == name) {
        let mut cycle = chain[cycle_start..].to_vec();
        cycle.push(name.to_string());
        return Err(TypeError::TypeAliasCycle(cycle));
    }

    let Some(ty_expr) = aliases.get(name) else {
        return env
            .resolve_type_alias(name)
            .ok_or_else(|| TypeError::UnboundVariable(name.to_string()));
    };

    chain.push(name.to_string());
    let result = resolve_program_type_expr(ty_expr, aliases, env, chain);
    chain.pop();
    result
}

fn resolve_program_type_expr(
    ty_expr: &crate::ast::TypeExpr,
    aliases: &HashMap<String, crate::ast::TypeExpr>,
    env: &TypeEnv,
    chain: &mut Vec<String>,
) -> Result<Type, TypeError> {
    match ty_expr {
        crate::ast::TypeExpr::Int => Ok(Type::Int),
        crate::ast::TypeExpr::Bool => Ok(Type::Bool),
        crate::ast::TypeExpr::Fun(arg, ret) => Ok(Type::Fun(
            Box::new(resolve_program_type_expr(arg, aliases, env, chain)?),
            Box::new(resolve_program_type_expr(ret, aliases, env, chain)?),
        )),
        crate::ast::TypeExpr::Alias(name) => resolve_program_type_alias(name, aliases, env, chain),
    }
}

/// Convert a `TypeAnnotation` to a Type, resolving names to concrete types.
///
/// Type variables are shared within this one annotation: every occurrence of
/// the same name becomes the same fresh, flexible type variable.
fn resolve_type_annotation(
    ty_ann: &crate::ast::TypeAnnotation,
    env: &mut TypeEnv,
) -> Result<Type, TypeError> {
    crate::kind_check::check_annotation_kinds(env, ty_ann)?;
    let mut vars = HashMap::new();
    resolve_annotation_with_vars(ty_ann, env, &mut vars)
}

/// Resolve `ty_ann` like `resolve_type_annotation`, reusing the type variables
/// already allocated for this annotation in `vars`.
fn resolve_annotation_with_vars(
    ty_ann: &crate::ast::TypeAnnotation,
    env: &mut TypeEnv,
    vars: &mut HashMap<String, Type>,
) -> Result<Type, TypeError> {
    match ty_ann {
        crate::ast::TypeAnnotation::Concrete(name) => {
            // Check if it's a basic type
            match name.as_str() {
                "Int" => Ok(Type::Int),
                "Bool" => Ok(Type::Bool),
                "Char" => Ok(Type::Char),
                "Float" => Ok(Type::Float),
                "()" => Ok(Type::Unit),
                // Kinds were checked by `resolve_type_annotation`, so a bare
                // parameterised data type here is a partial application.
                _ if env.data_arity(name).is_some() => Ok(Type::SumType(name.clone(), vec![])),
                // Try to resolve as type alias
                _ => env
                    .resolve_type_alias(name)
                    .ok_or_else(|| TypeError::UnboundVariable(name.clone())),
            }
        }
        crate::ast::TypeAnnotation::Var(name) => {
            // One fresh variable per name within this annotation, so
            // `fun (f : a -> a) -> f` links the argument and result types.
            Ok(vars
                .entry(name.clone())
                .or_insert_with(|| env.fresh_var())
                .clone())
        }
        crate::ast::TypeAnnotation::Fun(arg, ret) => {
            let arg_ty = resolve_annotation_with_vars(arg, env, vars)?;
            let ret_ty = resolve_annotation_with_vars(ret, env, vars)?;
            Ok(Type::Fun(Box::new(arg_ty), Box::new(ret_ty)))
        }
        crate::ast::TypeAnnotation::App(name, args) => {
            let arg_types = args
                .iter()
                .map(|arg| resolve_annotation_with_vars(arg, env, vars))
                .collect::<Result<Vec<Type>, TypeError>>()?;
            Ok(Type::SumType(name.clone(), arg_types))
        }
        crate::ast::TypeAnnotation::VarApp(name, args) => {
            let head = vars
                .entry(name.clone())
                .or_insert_with(|| env.fresh_var())
                .clone();
            let applied = args
                .iter()
                .map(|arg| resolve_annotation_with_vars(arg, env, vars))
                .collect::<Result<Vec<Type>, TypeError>>()?;
            // Annotation heads are type variables, so the fallback is unused.
            Ok(crate::types::apply_type_args(head.clone(), applied).unwrap_or(head))
        }
    }
}

/// Type inference for a binary operator application, given the already-inferred
/// left/right types are not yet known — infers both operands, then dispatches
/// on the operator to determine the result type (extracted from `infer` to
/// keep that function's line count manageable).
/// Type inference for `+ - * /`, given the already-inferred operand types and
/// substitutions (extracted from `infer_binop` to keep its line count down).
fn infer_arith_binop(
    left_ty: Type,
    right_ty: &Type,
    s1: Substitution,
    s2: Substitution,
) -> Result<(Type, Substitution), TypeError> {
    // Arithmetic operations work on Int and Float
    // Check if left type is Int or Float
    match &left_ty {
        Type::Int => {
            let s3 = unify(right_ty, &Type::Int)?;
            let subst = compose_owned(s3, compose_owned(s2, s1));
            Ok((Type::Int, subst))
        }
        Type::Float => {
            let s3 = unify(right_ty, &Type::Float)?;
            let subst = compose_owned(s3, compose_owned(s2, s1));
            Ok((Type::Float, subst))
        }
        Type::Var(_) => {
            // Try to unify with right type first
            let s3 = unify(&left_ty, right_ty)?;
            let unified_ty = apply_subst(&s3, &left_ty);

            // Now check if unified type is Int or Float
            match &unified_ty {
                Type::Int | Type::Float => {
                    let subst = compose_owned(s3, compose_owned(s2, s1));
                    Ok((unified_ty, subst))
                }
                Type::Var(_) => {
                    // Still a type variable, default to Int for arithmetic operations
                    let s4 = unify(&unified_ty, &Type::Int)?;
                    let subst = compose_owned(s4, compose_owned(s3, compose_owned(s2, s1)));
                    Ok((Type::Int, subst))
                }
                _ => Err(TypeError::UnificationError(
                    Box::new(unified_ty),
                    Box::new(Type::Int),
                )),
            }
        }
        _ => Err(TypeError::UnificationError(
            Box::new(left_ty),
            Box::new(Type::Int),
        )),
    }
}

/// Type inference for prefix negation `- e`, mirroring `infer_arith_binop`:
/// an `Int` or `Float` operand negates to the same type, an unresolved
/// operand defaults to `Int`, and any other operand type is an error.
fn infer_neg(operand: &Expr, env: &mut TypeEnv) -> Result<(TypedExpr, Substitution), TypeError> {
    let (operand_typed, s1) = infer_typed(operand, env)?;
    let operand_ty = apply_subst(&s1, &operand_typed.ty);
    let (result_ty, subst) = match operand_ty {
        Type::Int => (Type::Int, s1),
        Type::Float => (Type::Float, s1),
        Type::Var(_) => {
            let s2 = unify(&operand_ty, &Type::Int)?;
            (Type::Int, compose_owned(s2, s1))
        }
        other => {
            return Err(TypeError::UnificationError(
                Box::new(other),
                Box::new(Type::Int),
            ))
        }
    };
    Ok((
        TypedExpr {
            kind: TypedExprKind::Neg(Box::new(operand_typed)),
            ty: result_ty,
        },
        subst,
    ))
}

fn infer_binop(
    op: BinOp,
    left: &Expr,
    right: &Expr,
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    let (left_typed, s1) = infer_typed(left, env)?;
    let mut env1 = env.clone();
    apply_subst_env(&s1, &mut env1);

    let (right_typed, s2) = infer_typed(right, &mut env1)?;
    let left_ty = apply_subst(&s2, &left_typed.ty);

    let (result_ty, subst) = match op {
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
            infer_arith_binop(left_ty, &right_typed.ty, s1, s2)?
        }
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Neq => {
            // `==` and `!=` need an `Eq` instance and `< <= > >=` an `Ord`
            // instance for the shared operand type (no defaulting)
            let class = if matches!(op, BinOp::Eq | BinOp::Neq) {
                "Eq"
            } else {
                "Ord"
            };
            let s3 = unify(&left_ty, &right_typed.ty)?;
            let subst = compose_owned(s3, compose_owned(s2, s1));
            env.want(Constraint {
                class: class.to_string(),
                args: vec![apply_subst(&subst, &left_ty)],
            });
            (Type::Bool, subst)
        }
    };

    Ok((
        TypedExpr {
            kind: TypedExprKind::BinOp(op, Box::new(left_typed), Box::new(right_typed)),
            ty: result_ty,
        },
        subst,
    ))
}

/// Type inference for `let name [: Ty] = value in body` (extracted from
/// `infer` to keep its line count down).
fn infer_let(
    name: &str,
    ty_ann_opt: Option<&crate::ast::TypeAnnotation>,
    value: &Expr,
    body: &Expr,
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    let mark = env.wanted_mark();
    let (value_typed, s1) = infer_typed(value, env)?;

    if let Some(ty_ann) = ty_ann_opt {
        let annotated_ty = resolve_type_annotation(ty_ann, env)?;
        let s_ann = unify(&value_typed.ty, &annotated_ty)?;
        let s1 = compose_owned(s_ann, s1);

        let mut env1 = env.clone();
        apply_subst_env(&s1, &mut env1);

        let unified_ty = apply_subst(&s1, &value_typed.ty);
        let wanted = env1.take_wanted_since(mark);
        let scheme = env1.generalize_constrained(&unified_ty, wanted, &s1)?;
        env1.bind_local(name.to_string(), scheme.clone());

        let (body_typed, s2) = infer_typed(body, &mut env1)?;
        let subst = compose_owned(s2, s1);
        let ty = body_typed.ty.clone();
        Ok((
            TypedExpr {
                kind: TypedExprKind::Let(
                    name.to_string(),
                    ty_ann_opt.cloned(),
                    scheme,
                    Box::new(value_typed),
                    Box::new(body_typed),
                ),
                ty,
            },
            subst,
        ))
    } else {
        let mut env1 = env.clone();
        apply_subst_env(&s1, &mut env1);

        let value_ty = apply_subst(&s1, &value_typed.ty);
        let wanted = env1.take_wanted_since(mark);
        let scheme = env1.generalize_constrained(&value_ty, wanted, &s1)?;
        env1.bind_local(name.to_string(), scheme.clone());

        let (body_typed, s2) = infer_typed(body, &mut env1)?;
        let subst = compose_owned(s2, s1);
        let ty = body_typed.ty.clone();
        Ok((
            TypedExpr {
                kind: TypedExprKind::Let(
                    name.to_string(),
                    ty_ann_opt.cloned(),
                    scheme,
                    Box::new(value_typed),
                    Box::new(body_typed),
                ),
                ty,
            },
            subst,
        ))
    }
}

/// Type inference for `record_expr.field_name` (extracted from `infer` to
/// keep its line count down).
fn infer_field_access(
    record_expr: &Expr,
    field_name: &str,
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    let (record_typed, s1) = infer_typed(record_expr, env)?;
    let record_ty = apply_subst(&s1, &record_typed.ty);

    let field_ty = match record_ty {
        Type::Record(ref fields) => {
            if let Some(field_ty) = fields.get(field_name) {
                field_ty.clone()
            } else {
                let available: Vec<String> = fields.keys().cloned().collect();
                return Err(TypeError::FieldNotFound(field_name.to_string(), available));
            }
        }
        _ => return Err(TypeError::RecordExpected(format!("{record_ty}"))),
    };

    Ok((
        TypedExpr {
            kind: TypedExprKind::FieldAccess(Box::new(record_typed), field_name.to_string()),
            ty: field_ty,
        },
        s1,
    ))
}

/// Type inference for tuple projection `tuple_expr.index`. The tuple
/// expression is inferred and its substitution applied; a `Type::Tuple`
/// yields the element type at `index` (or `TupleIndexOutOfBounds`), and any
/// other type — including an unresolved type variable or `Unit` — is a
/// `TupleExpected` error, mirroring the `RecordExpected` precedent for field
/// access.
fn infer_tuple_proj(
    tuple_expr: &Expr,
    index: usize,
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    let (tuple_typed, s1) = infer_typed(tuple_expr, env)?;
    let tuple_ty = apply_subst(&s1, &tuple_typed.ty);

    let element_ty = match tuple_ty {
        Type::Tuple(ref elements) => match elements.get(index) {
            Some(element_ty) => element_ty.clone(),
            None => return Err(TypeError::TupleIndexOutOfBounds(index, elements.len())),
        },
        other => return Err(TypeError::TupleExpected(format!("{other}"))),
    };

    Ok((
        TypedExpr {
            kind: TypedExprKind::TupleProj(Box::new(tuple_typed), index),
            ty: element_ty,
        },
        s1,
    ))
}

/// Whether a constructor argument can be inferred directly in the caller's
/// environment without a clone: integer and character literals are pure
/// leaves, and a nested constructor application applies the same rule to
/// its own arguments; fresh variables come from the shared counter.
fn is_direct_constructor_arg(arg: &Expr) -> bool {
    matches!(arg, Expr::Constructor(..) | Expr::Char(_) | Expr::Int(_))
}

/// Type inference for a sum-type constructor application (extracted from
/// `infer` to keep its line count down).
fn infer_constructor(
    name: &str,
    args: &[Expr],
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    // Look up constructor information and clone it to avoid borrow issues
    if let Some(info) = env.lookup_constructor(name).cloned() {
        // Create a mapping from type parameters to fresh type variables
        let mut type_param_map = HashMap::new();
        for param in &info.type_params {
            type_param_map.insert(param.clone(), env.fresh_var());
        }

        // Type check each argument
        let mut subst = HashMap::new();
        let mut arg_types = Vec::new();
        let mut typed_args = Vec::new();

        for arg in args {
            // Infer each argument in an env carrying the substitution from the
            // earlier arguments, as `infer_tuple` does.
            // With an empty substitution `apply_subst_env` is a no-op, so
            // leaves and nested constructors are inferred in `env` directly;
            // this keeps long constructor chains (string literals) linear.
            let (typed_arg, s) = if subst.is_empty() && is_direct_constructor_arg(arg) {
                infer_typed(arg, env)?
            } else {
                let mut cloned_env = env.clone();
                apply_subst_env(&subst, &mut cloned_env);
                infer_typed(arg, &mut cloned_env)?
            };
            compose_subst_into(s, &mut subst);
            arg_types.push(typed_arg.ty.clone());
            typed_args.push(typed_arg);
        }

        // Check that the number of arguments matches
        if arg_types.len() != info.payload_types.len() {
            // Return an error for argument count mismatch
            return Err(TypeError::ConstructorArityMismatch(
                name.to_string(),
                info.payload_types.len(),
                arg_types.len(),
            ));
        }

        // Unify each argument with its expected type
        for (arg_ty, expected_annotation) in arg_types.iter().zip(&info.payload_types) {
            let expected_ty = type_annotation_to_type(expected_annotation, &type_param_map, env);
            // Resolve both sides under the running substitution first: a bare
            // template would let `compose_subst_into` overwrite an earlier binding
            // of the same type parameter variable, which is unsound.
            let s = unify(
                &apply_subst(&subst, arg_ty),
                &apply_subst(&subst, &expected_ty),
            )?;
            compose_subst_into(s, &mut subst);
        }

        // Create the result type
        let type_args: Vec<Type> = info
            .type_params
            .iter()
            .map(|param| apply_subst(&subst, &type_param_map[param]))
            .collect();

        let result_ty = Type::SumType(info.sum_type_name.clone(), type_args);
        Ok((
            TypedExpr {
                kind: TypedExprKind::Constructor(name.to_string(), typed_args),
                ty: result_ty,
            },
            subst,
        ))
    } else {
        // Constructor not declared by any `data` declaration: reject it before
        // inferring its arguments, so the constructor name is the reported error.
        Err(TypeError::UnknownConstructor(name.to_string()))
    }
}

/// Type a record pattern `{ f1: p1, ... }` against the scrutinee type.
/// A subset of the record's fields is permitted (the evaluator's record
/// pattern is partial). Any non-record scrutinee — including an unresolved
/// type variable — is a `RecordExpected` error.
fn infer_pattern_record(
    fields: &[(String, Pattern)],
    expected: &Type,
    env: &mut TypeEnv,
    bindings: &mut Vec<(String, Type)>,
) -> Result<(TypedPattern, Substitution), TypeError> {
    match expected {
        Type::Record(map) => {
            let mut subst = HashMap::new();
            let mut typed_fields = Vec::with_capacity(fields.len());
            for (field_name, sub_pattern) in fields {
                let Some(field_ty) = map.get(field_name) else {
                    let mut available: Vec<String> = map.keys().cloned().collect();
                    available.sort();
                    return Err(TypeError::FieldNotFound(field_name.clone(), available));
                };
                let field_ty = apply_subst(&subst, field_ty);
                let (typed_sub, s) = infer_pattern(sub_pattern, &field_ty, env, bindings)?;
                compose_subst_into(s, &mut subst);
                typed_fields.push((field_name.clone(), typed_sub));
            }
            Ok((
                typed_pattern(TypedPatternKind::Record(typed_fields), expected),
                subst,
            ))
        }
        other => Err(TypeError::RecordExpected(format!("{other}"))),
    }
}

/// Type a constructor pattern `Ctor p1 p2 ...` against the scrutinee type.
/// Registered constructors constrain the scrutinee to their sum type and
/// type their sub-patterns against the declared payloads. A constructor with
/// no `data` declaration is an `UnknownConstructor` error; string literals
/// desugar to `Cons`/`Nil`, so they need a `List` declaration in scope.
fn infer_pattern_constructor(
    name: &str,
    patterns: &[Pattern],
    expected: &Type,
    env: &mut TypeEnv,
    bindings: &mut Vec<(String, Type)>,
) -> Result<(TypedPattern, Substitution), TypeError> {
    if let Some(info) = env.lookup_constructor(name).cloned() {
        let type_args: Vec<Type> = info.type_params.iter().map(|_| env.fresh_var()).collect();
        let type_param_map: HashMap<String, Type> = info
            .type_params
            .iter()
            .cloned()
            .zip(type_args.iter().cloned())
            .collect();

        if patterns.len() != info.payload_types.len() {
            return Err(TypeError::ConstructorArityMismatch(
                name.to_string(),
                info.payload_types.len(),
                patterns.len(),
            ));
        }

        let sum_ty = Type::SumType(info.sum_type_name.clone(), type_args);
        let mut subst = unify(expected, &sum_ty)?;

        let mut items = Vec::with_capacity(patterns.len());
        for (sub_pattern, annotation) in patterns.iter().zip(&info.payload_types) {
            let payload = type_annotation_to_type(annotation, &type_param_map, env);
            let payload = apply_subst(&subst, &payload);
            let (typed_sub, s) = infer_pattern(sub_pattern, &payload, env, bindings)?;
            compose_subst_into(s, &mut subst);
            items.push(typed_sub);
        }
        let kind = TypedPatternKind::Constructor(name.to_string(), items);
        Ok((typed_pattern(kind, &sum_ty), subst))
    } else {
        Err(TypeError::UnknownConstructor(name.to_string()))
    }
}

/// Build a [`TypedPattern`] node of type `ty` (resolved later by
/// `resolve_pattern`).
fn typed_pattern(kind: TypedPatternKind, ty: &Type) -> TypedPattern {
    TypedPattern {
        kind,
        ty: ty.clone(),
    }
}

/// Apply `subst` to every `ty` in a typed pattern tree.
fn resolve_pattern(subst: &Substitution, pattern: &TypedPattern) -> TypedPattern {
    use TypedPatternKind as P;
    let kind = match &pattern.kind {
        P::Literal(_) | P::Var(_) | P::Wildcard => pattern.kind.clone(),
        P::Tuple(items) => P::Tuple(items.iter().map(|p| resolve_pattern(subst, p)).collect()),
        P::Record(fields) => P::Record(
            fields
                .iter()
                .map(|(name, p)| (name.clone(), resolve_pattern(subst, p)))
                .collect(),
        ),
        P::Constructor(name, args) => P::Constructor(
            name.clone(),
            args.iter().map(|p| resolve_pattern(subst, p)).collect(),
        ),
    };
    TypedPattern {
        kind,
        ty: apply_subst(subst, &pattern.ty),
    }
}

/// Type a pattern against the `expected` scrutinee type, collecting variable
/// bindings. Returns the typed pattern (types resolved later by
/// `resolve_pattern`) and the substitution produced by unifying the
/// pattern's shape with `expected`.
fn infer_pattern(
    pattern: &Pattern,
    expected: &Type,
    env: &mut TypeEnv,
    bindings: &mut Vec<(String, Type)>,
) -> Result<(TypedPattern, Substitution), TypeError> {
    match pattern {
        Pattern::Literal(lit) => {
            let lit_ty = match lit {
                Literal::Int(_) => Type::Int,
                Literal::Bool(_) => Type::Bool,
                Literal::Char(_) => Type::Char,
            };
            let s = unify(expected, &lit_ty)?;
            Ok((
                typed_pattern(TypedPatternKind::Literal(lit.clone()), &lit_ty),
                s,
            ))
        }
        Pattern::Var(name) => {
            bindings.push((name.clone(), expected.clone()));
            let kind = TypedPatternKind::Var(name.clone());
            Ok((typed_pattern(kind, expected), HashMap::new()))
        }
        Pattern::Wildcard => Ok((
            typed_pattern(TypedPatternKind::Wildcard, expected),
            HashMap::new(),
        )),
        Pattern::Tuple(patterns) => {
            if patterns.is_empty() {
                let s = unify(expected, &Type::Unit)?;
                let kind = TypedPatternKind::Tuple(Vec::new());
                return Ok((typed_pattern(kind, &Type::Unit), s));
            }
            let fresh: Vec<Type> = patterns.iter().map(|_| env.fresh_var()).collect();
            let mut subst = unify(expected, &Type::Tuple(fresh.clone()))?;
            let mut items = Vec::with_capacity(patterns.len());
            for (sub_pattern, fresh_ty) in patterns.iter().zip(&fresh) {
                let fresh_ty = apply_subst(&subst, fresh_ty);
                let (typed_sub, s) = infer_pattern(sub_pattern, &fresh_ty, env, bindings)?;
                compose_subst_into(s, &mut subst);
                items.push(typed_sub);
            }
            let kind = TypedPatternKind::Tuple(items);
            Ok((typed_pattern(kind, &Type::Tuple(fresh)), subst))
        }
        Pattern::Record(fields) => infer_pattern_record(fields, expected, env, bindings),
        Pattern::Constructor(name, patterns) => {
            infer_pattern_constructor(name, patterns, expected, env, bindings)
        }
    }
}

/// Checks that the arms of a `match` cover every value of the scrutinee type.
///
/// Resolves `scrut_ty` and each arm pattern under the final `subst`, then calls
/// `crate::match_coverage::check_match`; missing witnesses become
/// `TypeError::NonExhaustiveMatch`.
fn check_arm_coverage(
    subst: &Substitution,
    scrut_ty: &Type,
    arms: &[TypedMatchArm],
    env: &TypeEnv,
) -> Result<(), TypeError> {
    let resolved_ty = apply_subst(subst, scrut_ty);
    let resolved: Vec<TypedPattern> = arms
        .iter()
        .map(|arm| resolve_pattern(subst, &arm.pattern))
        .collect();
    let refs: Vec<&TypedPattern> = resolved.iter().collect();
    crate::match_coverage::check_match(&resolved_ty, &refs, env)
        .map_err(|missing| TypeError::NonExhaustiveMatch { missing })
}

/// Type inference for `match scrutinee with | p1 -> e1 | ...`. Each arm's
/// pattern is typed against the (substituted) scrutinee type, the pattern's
/// bindings extend a per-arm environment monomorphically, and every arm body
/// is unified into a single result type.
fn infer_match(
    scrutinee: &Expr,
    arms: &[(Pattern, Expr)],
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    let (scrut_typed, s0) = infer_typed(scrutinee, env)?;

    let result_ty = env.fresh_var();
    let mut subst = s0;
    let mut typed_arms = Vec::with_capacity(arms.len());

    for (pattern, body) in arms {
        let expected = apply_subst(&subst, &scrut_typed.ty);
        let mut bindings: Vec<(String, Type)> = Vec::new();
        let (arm_pattern, pattern_subst) = infer_pattern(pattern, &expected, env, &mut bindings)?;
        compose_subst_into(pattern_subst, &mut subst);

        let mut arm_env = env.clone();
        apply_subst_env(&subst, &mut arm_env);
        for (name, ty) in &bindings {
            arm_env.bind_local(name.clone(), TypeScheme::mono(apply_subst(&subst, ty)));
        }

        let (body_typed, body_subst) = infer_typed(body, &mut arm_env)?;
        compose_subst_into(body_subst, &mut subst);

        let arm_subst = unify(
            &apply_subst(&subst, &result_ty),
            &apply_subst(&subst, &body_typed.ty),
        )?;
        compose_subst_into(arm_subst, &mut subst);

        typed_arms.push(TypedMatchArm {
            pattern: arm_pattern,
            bindings,
            body: body_typed,
        });
    }

    check_arm_coverage(&subst, &scrut_typed.ty, &typed_arms, env)?;
    let ty = apply_subst(&subst, &result_ty);
    Ok((
        TypedExpr {
            kind: TypedExprKind::Match(Box::new(scrut_typed), typed_arms),
            ty,
        },
        subst,
    ))
}

/// Type inference for a tuple expression `(e1, e2, ...)`. The empty tuple is
/// the `Unit` type; otherwise each element is inferred left to right,
/// threading the accumulated substitution, and the result is `Type::Tuple`.
fn infer_tuple(
    elements: &[Expr],
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    if elements.is_empty() {
        return Ok((
            TypedExpr {
                kind: TypedExprKind::Tuple(vec![]),
                ty: Type::Unit,
            },
            HashMap::new(),
        ));
    }

    let mut subst = HashMap::new();
    let mut typed_elems = Vec::with_capacity(elements.len());

    for element in elements {
        let mut element_env = env.clone();
        apply_subst_env(&subst, &mut element_env);
        let (element_typed, element_subst) = infer_typed(element, &mut element_env)?;
        compose_subst_into(element_subst, &mut subst);
        typed_elems.push(element_typed);
    }

    let resolved: Vec<Type> = typed_elems
        .iter()
        .map(|e| apply_subst(&subst, &e.ty))
        .collect();

    Ok((
        TypedExpr {
            kind: TypedExprKind::Tuple(typed_elems),
            ty: Type::Tuple(resolved),
        },
        subst,
    ))
}

/// Type inference for `if cond then then_br else else_br` (extracted from
/// `infer` to keep its line count down).
fn infer_if(
    cond: &Expr,
    then_br: &Expr,
    else_br: &Expr,
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    let (cond_typed, s1) = infer_typed(cond, env)?;
    let s2 = unify(&cond_typed.ty, &Type::Bool)?;

    let mut env1 = env.clone();
    let cond_subst = compose_owned(s2, s1);
    apply_subst_env(&cond_subst, &mut env1);

    let (then_typed, s3) = infer_typed(then_br, &mut env1)?;

    let mut env2 = env1.clone();
    apply_subst_env(&s3, &mut env2);

    let (else_typed, s4) = infer_typed(else_br, &mut env2)?;

    let then_ty = apply_subst(&s4, &then_typed.ty);
    let s5 = unify(&then_ty, &else_typed.ty)?;

    let result_ty = apply_subst(&s5, &then_ty);
    let subst = compose_owned(s5, compose_owned(s4, compose_owned(s3, cond_subst)));

    Ok((
        TypedExpr {
            kind: TypedExprKind::If(
                Box::new(cond_typed),
                Box::new(then_typed),
                Box::new(else_typed),
            ),
            ty: result_ty,
        },
        subst,
    ))
}

/// Type inference for function application `func arg` (extracted from
/// `infer` to keep its line count down).
fn infer_app(
    func: &Expr,
    arg: &Expr,
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    let (func_typed, s1) = infer_typed(func, env)?;

    let mut env1 = env.clone();
    apply_subst_env(&s1, &mut env1);

    let (arg_typed, s2) = infer_typed(arg, &mut env1)?;

    let func_ty = apply_subst(&s2, &func_typed.ty);
    let result_ty = env1.fresh_var();

    let s3 = unify(
        &func_ty,
        &Type::Fun(Box::new(arg_typed.ty.clone()), Box::new(result_ty.clone())),
    )?;

    let result_ty = apply_subst(&s3, &result_ty);
    let subst = compose_owned(s3, compose_owned(s2, s1));

    Ok((
        TypedExpr {
            kind: TypedExprKind::App(Box::new(func_typed), Box::new(arg_typed)),
            ty: result_ty,
        },
        subst,
    ))
}

/// Type inference for `rec name -> body` via fixpoint typing (extracted from
/// `infer` to keep its line count down).
fn infer_rec(
    name: &str,
    body: &Expr,
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    // For recursive functions, we use fixpoint typing:
    // 1. Generate a fresh type variable for the recursive function
    // 2. Add it to the environment before checking the body
    // 3. Infer the type of the body with the recursive name bound
    // 4. Unify the inferred type with the assumed type

    let rec_ty = env.fresh_var();
    let mut extended_env = env.extend(name.to_string(), rec_ty.clone());

    let (body_typed, subst) = infer_typed(body, &mut extended_env)?;

    // The body type should be the same as the recursive function type
    // (after applying the substitution from inferring the body)
    let rec_ty = apply_subst(&subst, &rec_ty);
    let s2 = unify(&rec_ty, &body_typed.ty)?;

    let final_ty = apply_subst(&s2, &body_typed.ty);
    let final_subst = compose_owned(s2, subst);

    Ok((
        TypedExpr {
            kind: TypedExprKind::Rec(name.to_string(), Box::new(body_typed)),
            ty: final_ty,
        },
        final_subst,
    ))
}

/// Type inference for `fun param [: Ty] -> body` (extracted from `infer` to
/// keep its line count down).
fn infer_fun(
    param: &str,
    ty_ann_opt: Option<&crate::ast::TypeAnnotation>,
    body: &Expr,
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    let param_ty = if let Some(ty_ann) = ty_ann_opt {
        resolve_type_annotation(ty_ann, env)?
    } else {
        env.fresh_var()
    };

    let mut env1 = env.clone();
    env1.bind_local(param.to_string(), TypeScheme::mono(param_ty.clone()));

    let (body_typed, s1) = infer_typed(body, &mut env1)?;
    let param_ty = apply_subst(&s1, &param_ty);

    let fun_ty = Type::Fun(Box::new(param_ty), Box::new(body_typed.ty.clone()));
    Ok((
        TypedExpr {
            kind: TypedExprKind::Fun(param.to_string(), ty_ann_opt.cloned(), Box::new(body_typed)),
            ty: fun_ty,
        },
        s1,
    ))
}

/// Type inference for a record literal `{ f1 = e1, ... }` (extracted from
/// `infer` to keep its line count down).
fn infer_record(
    fields: &[(String, Expr)],
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    let mut field_types = HashMap::new();
    let mut typed_fields = Vec::with_capacity(fields.len());
    let mut subst = HashMap::new();

    for (name, expr) in fields {
        let (expr_typed, s) = infer_typed(expr, env)?;
        let ty = apply_subst(&subst, &expr_typed.ty);
        apply_subst_env(&s, env);
        compose_subst_into(s, &mut subst);
        field_types.insert(name.clone(), ty);
        typed_fields.push((name.clone(), expr_typed));
    }

    Ok((
        TypedExpr {
            kind: TypedExprKind::Record(typed_fields),
            ty: Type::Record(field_types),
        },
        subst,
    ))
}

/// Type inference for a `type Name ... = ...` definition node (extracted from
/// `infer` to keep its line count down).
fn infer_type_def(
    name: &str,
    type_params: &[String],
    constructors: &[(String, Vec<crate::ast::TypeAnnotation>)],
    body: &Expr,
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    check_not_builtin_type(name, constructors)?;
    let expanded = expand_ctor_aliases(constructors, name, env);
    let constructors = expanded.as_slice();
    let sig = crate::kind_check::DataSig {
        name,
        params: type_params,
        ctors: constructors,
    };
    // Captured now: inferring `body` may redefine `name` in `env`.
    let mut param_kinds = Vec::new();
    for (data_name, kinds) in crate::kind_check::infer_data_kinds(env, std::slice::from_ref(&sig))?
    {
        if data_name == name {
            param_kinds.clone_from(&kinds);
        }
        env.define_data_kinds(data_name, kinds);
    }
    for (ctor_name, payload_types) in constructors {
        let info = ConstructorInfo {
            type_params: type_params.to_vec(),
            payload_types: payload_types.clone(),
            sum_type_name: name.to_string(),
        };
        env.register_constructor(ctor_name.clone(), info);
    }

    let (body_typed, subst) = infer_typed(body, env)?;
    let ty = body_typed.ty.clone();
    Ok((
        TypedExpr {
            kind: TypedExprKind::TypeDef {
                name: name.to_string(),
                type_params: type_params.to_vec(),
                param_kinds,
                constructors: constructors.to_vec(),
                body: Box::new(body_typed),
            },
            ty,
        },
        subst,
    ))
}

/// Type inference for `type Name = TyExpr in body` (extracted from `infer` to
/// keep its line count down).
fn infer_type_alias(
    name: &str,
    ty_expr: &crate::ast::TypeExpr,
    body: &Expr,
    env: &mut TypeEnv,
) -> Result<(TypedExpr, Substitution), TypeError> {
    check_not_builtin_type(name, &[])?;
    let ty = resolve_type_expr(ty_expr, env)?;
    let mut new_env = env.clone();
    new_env.define_type_alias(name.to_string(), ty);

    let (body_typed, subst) = infer_typed(body, &mut new_env)?;

    let ty = body_typed.ty.clone();
    Ok((
        TypedExpr {
            kind: TypedExprKind::TypeAlias(name.to_string(), ty_expr.clone(), Box::new(body_typed)),
            ty,
        },
        subst,
    ))
}

/// Build a leaf typed node (literal / `Var`) with no
/// substitution to compose.
fn leaf(kind: TypedExprKind, ty: Type) -> (TypedExpr, Substitution) {
    (TypedExpr { kind, ty }, HashMap::new())
}

/// Type inference for expressions
///
/// # Errors
///
/// Returns a `TypeError` if `expr` contains an unbound variable, a type
/// mismatch that cannot be unified, an occurs-check failure, a constructor
/// applied with the wrong number of arguments, or any other static typing
/// violation detected during inference.
fn infer_typed(expr: &Expr, env: &mut TypeEnv) -> Result<(TypedExpr, Substitution), TypeError> {
    match expr {
        Expr::Int(n) => Ok(leaf(TypedExprKind::Int(*n), Type::Int)),
        Expr::Bool(b) => Ok(leaf(TypedExprKind::Bool(*b), Type::Bool)),
        Expr::Char(c) => Ok(leaf(TypedExprKind::Char(*c), Type::Char)),
        Expr::Float(x) => Ok(leaf(TypedExprKind::Float(*x), Type::Float)),
        Expr::Var(name) => {
            let (ty, args) = env
                .lookup_instantiated(name)
                .or_else(|| env.lookup_method(name))
                .ok_or_else(|| env.unbound_variable(name))?;
            Ok(leaf(TypedExprKind::Var(name.clone(), args), ty))
        }
        Expr::BinOp(op, left, right) => infer_binop(*op, left, right, env),
        Expr::Neg(operand) => infer_neg(operand, env),
        Expr::If(cond, then_br, else_br) => infer_if(cond, then_br, else_br, env),
        Expr::Let(name, ty_ann_opt, value, body) => {
            infer_let(name, ty_ann_opt.as_ref(), value, body, env)
        }
        Expr::Fun(param, ty_ann_opt, body) => infer_fun(param, ty_ann_opt.as_ref(), body, env),
        Expr::App(func, arg) => infer_app(func, arg, env),
        Expr::Rec(name, body) => infer_rec(name, body, env),
        Expr::Tuple(elements) => infer_tuple(elements, env),
        Expr::TupleProj(tuple_expr, index) => infer_tuple_proj(tuple_expr, *index, env),
        Expr::Match(scrutinee, arms) => infer_match(scrutinee, arms, env),
        Expr::TypeAlias(name, ty_expr, body) => infer_type_alias(name, ty_expr, body, env),
        Expr::Record(fields) => infer_record(fields, env),
        Expr::FieldAccess(record_expr, field_name) => {
            infer_field_access(record_expr, field_name, env)
        }
        Expr::TypeDef {
            name,
            type_params,
            constructors,
            body,
        } => infer_type_def(name, type_params, constructors, body, env),
        Expr::Constructor(name, args) => infer_constructor(name, args, env),
    }
}

/// Type inference for expressions (type-only wrapper over `infer_typed`).
///
/// The caller owns `env`'s shared wanted-constraint accumulator: class
/// constraints pushed during inference stay in it and are not checked here.
/// `typecheck_typed` uses a fresh environment, so it is isolated.
///
/// # Errors
///
/// Returns a `TypeError` for any static typing violation; see `infer_typed`.
pub fn infer(expr: &Expr, env: &mut TypeEnv) -> Result<(Type, Substitution), TypeError> {
    infer_typed(expr, env).map(|(typed, subst)| (typed.ty, subst))
}

/// Apply `subst` to every `ty` in a typed tree (and every match-arm binding),
/// producing a fully resolved typed AST.
fn resolve_typed(subst: &Substitution, typed: &TypedExpr) -> TypedExpr {
    use TypedExprKind as K;
    let kind = match &typed.kind {
        K::Int(_) | K::Bool(_) | K::Char(_) | K::Float(_) => typed.kind.clone(),
        K::Var(name, args) => K::Var(
            name.clone(),
            args.iter().map(|arg| apply_subst(subst, arg)).collect(),
        ),
        K::BinOp(op, l, r) => K::BinOp(
            *op,
            Box::new(resolve_typed(subst, l)),
            Box::new(resolve_typed(subst, r)),
        ),
        K::If(c, t, e) => K::If(
            Box::new(resolve_typed(subst, c)),
            Box::new(resolve_typed(subst, t)),
            Box::new(resolve_typed(subst, e)),
        ),
        K::Let(n, ann, scheme, v, b) => K::Let(
            n.clone(),
            ann.clone(),
            resolve_scheme(subst, scheme),
            Box::new(resolve_typed(subst, v)),
            Box::new(resolve_typed(subst, b)),
        ),
        K::Fun(p, ann, b) => K::Fun(p.clone(), ann.clone(), Box::new(resolve_typed(subst, b))),
        K::App(f, a) => K::App(
            Box::new(resolve_typed(subst, f)),
            Box::new(resolve_typed(subst, a)),
        ),
        K::Rec(n, b) => K::Rec(n.clone(), Box::new(resolve_typed(subst, b))),
        K::Match(s, arms) => K::Match(
            Box::new(resolve_typed(subst, s)),
            arms.iter()
                .map(|arm| TypedMatchArm {
                    pattern: resolve_pattern(subst, &arm.pattern),
                    bindings: arm
                        .bindings
                        .iter()
                        .map(|(name, ty)| (name.clone(), apply_subst(subst, ty)))
                        .collect(),
                    body: resolve_typed(subst, &arm.body),
                })
                .collect(),
        ),
        K::Tuple(elems) => K::Tuple(elems.iter().map(|e| resolve_typed(subst, e)).collect()),
        K::TupleProj(t, i) => K::TupleProj(Box::new(resolve_typed(subst, t)), *i),
        K::Neg(inner) => K::Neg(Box::new(resolve_typed(subst, inner))),
        K::TypeAlias(n, te, b) => {
            K::TypeAlias(n.clone(), te.clone(), Box::new(resolve_typed(subst, b)))
        }
        K::Record(fields) => K::Record(
            fields
                .iter()
                .map(|(name, e)| (name.clone(), resolve_typed(subst, e)))
                .collect(),
        ),
        K::FieldAccess(r, name) => K::FieldAccess(Box::new(resolve_typed(subst, r)), name.clone()),
        K::TypeDef {
            name,
            type_params,
            param_kinds,
            constructors,
            body,
        } => K::TypeDef {
            name: name.clone(),
            type_params: type_params.clone(),
            param_kinds: param_kinds.clone(),
            constructors: constructors.clone(),
            body: Box::new(resolve_typed(subst, body)),
        },
        K::Constructor(name, args) => K::Constructor(
            name.clone(),
            args.iter().map(|a| resolve_typed(subst, a)).collect(),
        ),
    };
    TypedExpr {
        kind,
        ty: apply_subst(subst, &typed.ty),
    }
}

/// Apply `subst` to a let-generalized `scheme`, leaving its quantified
/// variables untouched so they still name the `Type::Var`s of the value.
fn resolve_scheme(subst: &Substitution, scheme: &TypeScheme) -> TypeScheme {
    let mut inner = subst.clone();
    for var in &scheme.vars {
        inner.remove(var);
    }
    TypeScheme {
        vars: scheme.vars.clone(),
        ty: apply_subst(&inner, &scheme.ty),
        constraints: scheme
            .constraints
            .iter()
            .map(|constraint| apply_subst_constraint(&inner, constraint))
            .collect(),
    }
}

/// Type check an expression, returning the fully resolved typed AST.
///
/// # Errors
///
/// Returns a `TypeError` for any static typing violation; see [`infer`].
pub fn typecheck_typed(expr: &Expr) -> Result<TypedExpr, TypeError> {
    let mut env = TypeEnv::new();
    let (typed, subst) = infer_typed(expr, &mut env)?;
    let resolved = resolve_typed(&subst, &typed);
    check_no_residual(&env, &subst, Some(&resolved.ty))?;
    Ok(resolved)
}

/// Infer the optional trailing program body, then check every constraint
/// still wanted in `program_env`. A program without a body has type `Int`.
/// Also returns the body's accepted residual constraints.
fn infer_program_body(
    body: Option<&Expr>,
    program_env: &mut TypeEnv,
) -> Result<(Option<TypedExpr>, Type, Vec<Constraint>), TypeError> {
    let Some(body) = body else {
        check_no_residual(program_env, &HashMap::new(), None)?;
        return Ok((None, Type::Int, Vec::new()));
    };
    let (typed, subst) = infer_typed(body, program_env)?;
    let resolved = resolve_typed(&subst, &typed);
    let body_constraints = check_no_residual(program_env, &subst, Some(&resolved.ty))?;
    let ty = resolved.ty.clone();
    Ok((Some(resolved), ty, body_constraints))
}

/// What `infer_output_body` returns: the typed body, its type, its accepted
/// residual constraints, and the type of the body itself (before any output
/// wrapping or defaulting).
type OutputBody = (Option<TypedExpr>, Type, Vec<Constraint>, Type);

/// The body check of [`typecheck_program_output_with_env`]. A missing body,
/// or one whose type prints natively (see
/// [`crate::output::prints_natively`]), is checked as by
/// `infer_program_body`. A body whose type mentions a function has no
/// `Show` instance. Any other body is checked as `$show body`, with the
/// type variables of its type defaulted by `output_defaults`.
///
/// The body is first inferred on a scratch copy of `program_env` to learn
/// its type, so the reported body type is exactly the one the unwrapped
/// check gives.
fn infer_output_body(
    body: Option<&Expr>,
    program_env: &mut TypeEnv,
) -> Result<OutputBody, TypeError> {
    let Some(expr) = body else {
        let (typed, ty, constraints) = infer_program_body(None, program_env)?;
        let shown = ty.clone();
        return Ok((typed, ty, constraints, shown));
    };
    let mut scratch = program_env.clone();
    scratch.wanted = Rc::default();
    scratch.method_uses = Rc::default();
    let (guess, guess_subst) = infer_typed(expr, &mut scratch)?;
    let shown = apply_subst(&guess_subst, &guess.ty);
    if crate::output::prints_natively(&shown) {
        let (typed, ty, constraints) = infer_program_body(body, program_env)?;
        return Ok((typed, ty, constraints, shown));
    }
    if mentions_function(&shown) {
        let constraint = Constraint {
            class: SHOW_CLASS.to_string(),
            args: vec![shown],
        };
        return Err(TypeError::NoInstance(constraint.to_string()));
    }
    if !program_env.methods.contains_key(SHOW_ALIAS) {
        return Err(program_env.unbound_variable(SHOW_METHOD));
    }
    let wrapped = Expr::App(
        Box::new(Expr::Var(SHOW_ALIAS.to_string())),
        Box::new(expr.clone()),
    );
    let (typed, mut subst) = infer_typed(&wrapped, program_env)?;
    // Invariant: `wrapped` is an application, and inference keeps the shape
    // of its expression, so this branch is unreachable.
    let TypedExprKind::App(_, arg) = &typed.kind else {
        return Err(TypeError::UnboundVariable(SHOW_ALIAS.to_string()));
    };
    let arg_ty = apply_subst(&subst, &arg.ty);
    let pending = program_env.take_wanted_since(0);
    let residual = program_env.reduce_constraints(pending.clone(), &subst)?;
    subst.extend(output_defaults(&residual, &arg_ty)?);
    let body_constraints = program_env.reduce_constraints(pending, &subst)?;
    let resolved = resolve_typed(&subst, &typed);
    let ty = resolved.ty.clone();
    Ok((Some(resolved), ty, body_constraints, shown))
}

/// Whether `ty` mentions a function type anywhere.
fn mentions_function(ty: &Type) -> bool {
    match ty {
        Type::Fun(..) => true,
        Type::Record(fields) => fields.values().any(mentions_function),
        Type::SumType(_, args) | Type::Tuple(args) | Type::VarApp(_, args) => {
            args.iter().any(mentions_function)
        }
        Type::Int | Type::Bool | Type::Char | Type::Float | Type::Unit | Type::Var(_) => false,
    }
}

/// Adds every type variable of `ty` that heads a type application (a
/// higher-kinded variable) to `heads`.
fn var_app_heads(ty: &Type, heads: &mut HashSet<TypeVar>) {
    match ty {
        Type::VarApp(head, args) => {
            heads.insert(head.clone());
            for arg in args {
                var_app_heads(arg, heads);
            }
        }
        Type::Fun(param, result) => {
            var_app_heads(param, heads);
            var_app_heads(result, heads);
        }
        Type::Record(fields) => {
            for field in fields.values() {
                var_app_heads(field, heads);
            }
        }
        Type::SumType(_, args) | Type::Tuple(args) => {
            for arg in args {
                var_app_heads(arg, heads);
            }
        }
        Type::Int | Type::Bool | Type::Char | Type::Float | Type::Unit | Type::Var(_) => {}
    }
}

/// The output defaults (TM-8d) for a body of type `shown` checked as
/// `$show body`: `Unit` for every first-order type variable of `shown`
/// (one that never heads a type application), provided every residual
/// constraint in `residual` is `Show`, `Eq` or `Ord` at one of those
/// variables.
///
/// # Errors
///
/// `AmbiguousConstraint` for the first residual constraint of any other form.
fn output_defaults(residual: &[Constraint], shown: &Type) -> Result<Substitution, TypeError> {
    let mut heads = HashSet::new();
    var_app_heads(shown, &mut heads);
    let vars: HashSet<TypeVar> = free_type_vars(shown).difference(&heads).cloned().collect();
    if let Some(blocking) = residual
        .iter()
        .find(|constraint| !defaultable(constraint, &vars))
    {
        return Err(TypeError::AmbiguousConstraint(blocking.to_string()));
    }
    Ok(vars.into_iter().map(|var| (var, Type::Unit)).collect())
}

/// Whether `constraint` is `Show`, `Eq` or `Ord` at a bare type variable in `vars`.
fn defaultable(constraint: &Constraint, vars: &HashSet<TypeVar>) -> bool {
    let builtin = matches!(constraint.class.as_str(), SHOW_CLASS | "Eq" | "Ord");
    builtin && matches!(constraint.args.as_slice(), [Type::Var(var)] if vars.contains(var))
}

/// Public API for type checking
///
/// # Errors
///
/// Returns a `TypeError` if `expr` fails to type-check; see [`infer`] for the
/// specific error conditions.
pub fn typecheck(expr: &Expr) -> Result<Type, TypeError> {
    Ok(typecheck_typed(expr)?.ty)
}

/// Infer, annotation-check, generalize, and bind one top-level `let` into
/// `program_env`, returning the resolved typed value and its scheme.
fn infer_decl_let(
    name: &str,
    ty_ann: Option<&crate::ast::TypeAnnotation>,
    value: &Expr,
    program_env: &mut TypeEnv,
) -> Result<(TypedExpr, TypeScheme), TypeError> {
    let mark = program_env.wanted_mark();
    let (typed_value, mut subst) = infer_typed(value, program_env)?;
    let value_ty = typed_value.ty.clone();
    if let Some(ty_ann) = ty_ann {
        let annotated_ty = resolve_type_annotation(ty_ann, program_env)?;
        let annotation_subst = unify(&value_ty, &annotated_ty)?;
        compose_subst_into(annotation_subst, &mut subst);
    }
    apply_subst_env(&subst, program_env);
    let resolved_value = resolve_typed(&subst, &typed_value);
    let value_ty = apply_subst(&subst, &value_ty);
    let wanted = program_env.take_wanted_since(mark);
    let scheme = program_env.generalize_constrained(&value_ty, wanted, &subst)?;
    program_env.bind(name.to_string(), scheme.clone());
    Ok((resolved_value, scheme))
}

/// Whether the type variable `name` occurs anywhere in `ann`.
fn annotation_mentions_var(ann: &crate::ast::TypeAnnotation, name: &str) -> bool {
    use crate::ast::TypeAnnotation as Ann;
    match ann {
        Ann::Concrete(_) => false,
        Ann::Var(var) => var == name,
        Ann::Fun(arg, ret) => {
            annotation_mentions_var(arg, name) || annotation_mentions_var(ret, name)
        }
        Ann::App(_, args) => args.iter().any(|arg| annotation_mentions_var(arg, name)),
        Ann::VarApp(var, args) => {
            var == name || args.iter().any(|arg| annotation_mentions_var(arg, name))
        }
    }
}

/// Check one `class` declaration, register the class and its methods in
/// `program_env`, and return its typed declaration.
///
/// The parameter's kind is inferred from all method signatures. Each method
/// scheme quantifies the parameter first, then the signature's other type
/// variables, under the single constraint `name param`.
fn check_class_decl(
    name: &str,
    param: &str,
    superclasses: &[(String, String)],
    methods: &[(String, crate::ast::TypeAnnotation)],
    doc: Option<&str>,
    program_env: &mut TypeEnv,
) -> Result<TypedDecl, TypeError> {
    if program_env.classes.contains_key(name) {
        return Err(TypeError::DuplicateClass(name.to_string()));
    }
    let param_kind = crate::kind_check::infer_class_param_kind(program_env, param, methods)?;
    let supers = resolve_superclasses(param, &param_kind, superclasses, program_env)?;
    let param_var = TypeVar(program_env.next_var.get());
    program_env.advance_past(&param_var);
    let mut schemes: Vec<(String, TypeScheme)> = Vec::with_capacity(methods.len());
    for (method, sig) in methods {
        let declared = schemes.iter().any(|(seen, _)| seen == method);
        if declared || program_env.methods.contains_key(method) {
            return Err(TypeError::DuplicateMethod(method.clone()));
        }
        if !annotation_mentions_var(sig, param) {
            return Err(TypeError::MethodSignatureMissingClassParam {
                class: name.to_string(),
                method: method.clone(),
            });
        }
        let mut vars = HashMap::from([(param.to_string(), Type::Var(param_var.clone()))]);
        let ty = resolve_annotation_with_vars(sig, program_env, &mut vars)?;
        schemes.push((method.clone(), class_method_scheme(name, &param_var, ty)));
    }
    for (method, scheme) in &schemes {
        let info = MethodInfo {
            class: name.to_string(),
            scheme: scheme.clone(),
        };
        Rc::make_mut(&mut program_env.methods).insert(method.clone(), info);
    }
    let class = ClassInfo {
        param: param.to_string(),
        param_kind: param_kind.clone(),
        methods: schemes.clone(),
        superclasses: supers.clone(),
    };
    Rc::make_mut(&mut program_env.classes).insert(name.to_string(), class);
    Ok(TypedDecl::Class {
        name: name.to_string(),
        param: param.to_string(),
        param_kind,
        methods: schemes,
        superclasses: supers,
        doc: doc.map(str::to_string),
    })
}

/// Resolve the superclass context of a class with parameter `param` of
/// kind `param_kind`: each superclass must already be declared
/// (`UnknownClass`), constrain `param` exactly once
/// (`InvalidSuperclassContext`) and take a parameter of the same kind
/// (`KindMismatch(var, superclass kind, class kind)`). Because a superclass
/// must already exist, self-reference and cycles are impossible.
fn resolve_superclasses(
    param: &str,
    param_kind: &parlang_core::Kind,
    superclasses: &[(String, String)],
    env: &TypeEnv,
) -> Result<Vec<String>, TypeError> {
    let mut resolved: Vec<String> = Vec::with_capacity(superclasses.len());
    for (class, var) in superclasses {
        let Some(info) = env.class_info(class) else {
            return Err(TypeError::UnknownClass(class.clone()));
        };
        if var != param || resolved.contains(class) {
            return Err(TypeError::InvalidSuperclassContext(format!(
                "{class} {var}"
            )));
        }
        if info.param_kind != *param_kind {
            return Err(TypeError::KindMismatch(
                var.clone(),
                info.param_kind.to_string(),
                param_kind.to_string(),
            ));
        }
        resolved.push(class.clone());
    }
    Ok(resolved)
}

/// A validated instance head, shared by the checks of its method bodies.
struct InstanceHead {
    /// Rendered instance for error messages, e.g. `Eq (Option a)`.
    label: String,
    /// Resolved head type, e.g. `Option t3`.
    head: Type,
    /// Distinct type variables of `head`, in argument order.
    vars: Vec<TypeVar>,
    /// Context constraints over `vars`.
    context: Vec<Constraint>,
}

/// Render the instance `class head` for error messages, e.g. `Eq (Option a)`.
fn instance_label(class: &str, head: &crate::ast::TypeAnnotation) -> String {
    use crate::ast::TypeAnnotation as Ann;
    match head {
        Ann::App(..) | Ann::VarApp(..) => format!("{class} ({head})"),
        Ann::Concrete(_) | Ann::Var(_) | Ann::Fun(..) => format!("{class} {head}"),
    }
}

/// Resolved instance head: the head type, its type variables in argument
/// order, and the type allocated for each head variable name.
type InstanceHeadResolution = (Type, Vec<TypeVar>, HashMap<String, Type>);

/// Validate the Haskell 98 instance head `head` and resolve it.
///
/// The head must be a base type or a data type, bare or applied to distinct
/// type variables, and must have the class parameter's kind `param_kind`.
/// Returns the resolved head, its type variables in argument order, and the
/// type allocated for each head variable name.
fn check_instance_head(
    label: &str,
    head: &crate::ast::TypeAnnotation,
    param_kind: &parlang_core::Kind,
    env: &mut TypeEnv,
) -> Result<InstanceHeadResolution, TypeError> {
    use crate::ast::TypeAnnotation as Ann;
    let invalid = || TypeError::InvalidInstanceHead(label.to_string());
    let (name, args): (&String, &[Ann]) = match head {
        Ann::Concrete(name) if name == "()" => return Err(invalid()),
        Ann::Concrete(name) => (name, &[]),
        Ann::App(name, args) => (name, args.as_slice()),
        Ann::Var(_) | Ann::VarApp(..) | Ann::Fun(..) => return Err(invalid()),
    };
    let base = matches!(name.as_str(), "Int" | "Bool" | "Char" | "Float");
    if !base && env.data_kinds(name).is_none() {
        if env.resolve_type_alias(name).is_some() {
            return Err(TypeError::TypeSynonymInstance(label.to_string()));
        }
        return Err(TypeError::UnboundVariable(name.clone()));
    }
    let mut names = HashMap::new();
    let mut vars = Vec::with_capacity(args.len());
    for arg in args {
        let Ann::Var(var_name) = arg else {
            return Err(invalid());
        };
        if names.contains_key(var_name) {
            return Err(invalid());
        }
        let var = TypeVar(env.next_var.get());
        env.advance_past(&var);
        names.insert(var_name.clone(), Type::Var(var.clone()));
        vars.push(var);
    }
    crate::kind_check::check_instance_head_kind(env, head, param_kind)?;
    let head_ty = resolve_annotation_with_vars(head, env, &mut names)?;
    Ok((head_ty, vars, names))
}

/// Resolve the instance `context`: each constraint must name a known class
/// and a head variable from `names`.
fn resolve_instance_context(
    context: &[(String, String)],
    names: &HashMap<String, Type>,
    env: &TypeEnv,
) -> Result<Vec<Constraint>, TypeError> {
    let mut resolved = Vec::with_capacity(context.len());
    for (class, var) in context {
        if env.class_info(class).is_none() {
            return Err(TypeError::UnknownClass(class.clone()));
        }
        let Some(ty) = names.get(var) else {
            return Err(TypeError::InvalidInstanceContext(format!("{class} {var}")));
        };
        resolved.push(Constraint {
            class: class.clone(),
            args: vec![ty.clone()],
        });
    }
    Ok(resolved)
}

/// Check that each class of the instance `context` takes a parameter of the
/// kind its variable has in the instance `head`.
///
/// A mismatch is `KindMismatch(var, expected, found)`: `expected` is the
/// class parameter kind and `found` is the kind of the head variable.
/// Unknown classes were already rejected by `resolve_instance_context`.
fn check_context_kinds(
    context: &[(String, String)],
    head: &crate::ast::TypeAnnotation,
    env: &TypeEnv,
) -> Result<(), TypeError> {
    let crate::ast::TypeAnnotation::App(head_name, params) = head else {
        return Ok(());
    };
    let Some(kinds) = env.data_kinds(head_name) else {
        return Ok(());
    };
    for (class, var) in context {
        let Some(info) = env.class_info(class) else {
            continue;
        };
        let position = params
            .iter()
            .position(|ann| matches!(ann, crate::ast::TypeAnnotation::Var(name) if name == var));
        let Some(found) = position.and_then(|index| kinds.get(index)) else {
            continue;
        };
        if *found != info.param_kind {
            return Err(TypeError::KindMismatch(
                var.clone(),
                info.param_kind.to_string(),
                found.to_string(),
            ));
        }
    }
    Ok(())
}

/// Check that `defined` names every method of `class_methods` exactly once
/// and nothing else (no default methods yet).
fn check_instance_method_set(
    label: &str,
    class_methods: &[(String, TypeScheme)],
    defined: &[(String, Expr)],
) -> Result<(), TypeError> {
    for (index, (method, _)) in defined.iter().enumerate() {
        if !class_methods.iter().any(|(name, _)| name == method) {
            return Err(TypeError::UnknownInstanceMethod {
                instance: label.to_string(),
                method: method.clone(),
            });
        }
        if defined.iter().take(index).any(|(name, _)| name == method) {
            return Err(TypeError::DuplicateInstanceMethod {
                instance: label.to_string(),
                method: method.clone(),
            });
        }
    }
    for (method, _) in class_methods {
        if !defined.iter().any(|(name, _)| name == method) {
            return Err(TypeError::MissingInstanceMethod {
                instance: label.to_string(),
                method: method.clone(),
            });
        }
    }
    Ok(())
}

/// The images under `solution` of the `rigid` type variables of the
/// instance method `method`. Each image must be a distinct type variable
/// not in `free_in_env`; otherwise the method is
/// `InstanceMethodTooSpecific`.
fn check_rigid_images(
    instance: &InstanceHead,
    method: &str,
    rigid: &[TypeVar],
    solution: &Substitution,
    free_in_env: &HashSet<TypeVar>,
) -> Result<Vec<TypeVar>, TypeError> {
    let too_specific = || TypeError::InstanceMethodTooSpecific {
        instance: instance.label.clone(),
        method: method.to_string(),
    };
    let mut images: Vec<TypeVar> = Vec::with_capacity(rigid.len());
    for var in rigid {
        let Type::Var(image) = apply_subst(solution, &Type::Var(var.clone())) else {
            return Err(too_specific());
        };
        if images.contains(&image) || free_in_env.contains(&image) {
            return Err(too_specific());
        }
        images.push(image);
    }
    Ok(images)
}

/// Check that every constraint in `residual` is one of the `givens`. The
/// first other constraint is `NoInstance` when all its type variables are
/// rigid `images`, and `AmbiguousConstraint` otherwise.
fn check_residual_entailed(
    residual: &[Constraint],
    givens: &[Constraint],
    images: &[TypeVar],
) -> Result<(), TypeError> {
    let Some(constraint) = residual
        .iter()
        .find(|constraint| !givens.contains(constraint))
    else {
        return Ok(());
    };
    let text = constraint.to_string();
    let rigid_only = constraint_vars(constraint)
        .iter()
        .all(|var| images.contains(var));
    if rigid_only {
        return Err(TypeError::NoInstance(text));
    }
    Err(TypeError::AmbiguousConstraint(text))
}

/// Infer the body of the instance method `method` and check it against the
/// class method scheme `scheme` instantiated at the instance head. Returns
/// the resolved typed body.
///
/// The head variables and the scheme's other quantified variables must stay
/// rigid (see `check_rigid_images`). Every constraint the body wants must
/// follow from the instance context closed under superclasses (see
/// `check_residual_entailed` and `superclass_closure`).
fn check_instance_method(
    instance: &InstanceHead,
    method: &str,
    scheme: &TypeScheme,
    body: &Expr,
    env: &mut TypeEnv,
) -> Result<TypedExpr, TypeError> {
    let mut signature = Substitution::new();
    let mut rigid = instance.vars.clone();
    if let Some((param, others)) = scheme.vars.split_first() {
        signature.insert(param.clone(), instance.head.clone());
        for var in others {
            let fresh = TypeVar(env.next_var.get());
            env.advance_past(&fresh);
            signature.insert(var.clone(), Type::Var(fresh.clone()));
            rigid.push(fresh);
        }
    }
    let expected = apply_subst(&signature, &scheme.ty);
    let mark = env.wanted_mark();
    let (typed, body_subst) = infer_typed(body, env)?;
    let inferred = apply_subst(&body_subst, &typed.ty);
    let expected_subst = unify(&inferred, &expected)?;
    let solution = compose_owned(expected_subst, body_subst);
    let free_in_env = env.free_vars();
    let images = check_rigid_images(instance, method, &rigid, &solution, &free_in_env)?;
    let givens: Vec<Constraint> = instance
        .context
        .iter()
        .map(|given| apply_subst_constraint(&solution, given))
        .collect();
    let wanted = env.take_wanted_since(mark);
    let residual = env.reduce_constraints(wanted, &solution)?;
    let givens = env.superclass_closure(&givens);
    check_residual_entailed(&residual, &givens, &images)?;
    Ok(resolve_typed(&solution, &typed))
}

/// Check that every superclass `S` of `class_info` has an instance at
/// `head`, declared earlier in source order. A missing instance surfaces as
/// the `NoInstance` returned by `reduce_constraints`; an instance whose
/// context does not follow from `context` closed under superclasses (see
/// `superclass_closure`) is `NoInstance` of `S head`.
fn check_superclass_instances(
    class_info: &ClassInfo,
    head: &Type,
    context: &[Constraint],
    env: &TypeEnv,
) -> Result<(), TypeError> {
    let givens = env.superclass_closure(context);
    for superclass in &class_info.superclasses {
        let wanted = Constraint {
            class: superclass.clone(),
            args: vec![head.clone()],
        };
        let text = wanted.to_string();
        let residual = env.reduce_constraints(vec![wanted], &Substitution::new())?;
        if residual
            .iter()
            .any(|constraint| !givens.contains(constraint))
        {
            return Err(TypeError::NoInstance(text));
        }
    }
    Ok(())
}

/// Check one `instance` declaration of `class`, register it in
/// `program_env`, and return its typed declaration.
///
/// Haskell 98 rules: the class exists; the head passes
/// `check_instance_head`; the context constrains head variables only, at
/// their kinds (see `check_context_kinds`); the
/// instance defines exactly the class methods; no earlier instance of
/// `class` (built-ins included) overlaps the head. The instance is
/// registered before its method bodies are checked, so a body may use the
/// instance itself.
fn check_instance_decl(
    class: &str,
    context: &[(String, String)],
    head: &crate::ast::TypeAnnotation,
    methods: &[(String, Expr)],
    doc: Option<&str>,
    program_env: &mut TypeEnv,
) -> Result<TypedDecl, TypeError> {
    let Some(class_info) = program_env.class_info(class).cloned() else {
        return Err(TypeError::UnknownClass(class.to_string()));
    };
    let label = instance_label(class, head);
    let (head_ty, vars, names) =
        check_instance_head(&label, head, &class_info.param_kind, program_env)?;
    let constraints = resolve_instance_context(context, &names, program_env)?;
    check_context_kinds(context, head, program_env)?;
    check_superclass_instances(&class_info, &head_ty, &constraints, program_env)?;
    check_instance_method_set(&label, &class_info.methods, methods)?;
    let overlaps = program_env.instances.get(class).is_some_and(|known| {
        known.iter().any(|other| {
            match_instance_head(&other.head, &head_ty).is_some()
                || match_instance_head(&head_ty, &other.head).is_some()
        })
    });
    if overlaps {
        return Err(TypeError::DuplicateInstance(label));
    }
    let registered = InstanceInfo {
        head: head_ty.clone(),
        context: constraints.clone(),
    };
    Rc::make_mut(&mut program_env.instances)
        .entry(class.to_string())
        .or_default()
        .push(registered);
    let instance = InstanceHead {
        label,
        head: head_ty,
        vars,
        context: constraints,
    };
    let mut typed_methods = Vec::with_capacity(methods.len());
    for (method, body) in methods {
        let Some((_, scheme)) = class_info.methods.iter().find(|(name, _)| name == method) else {
            return Err(TypeError::UnknownInstanceMethod {
                instance: instance.label.clone(),
                method: method.clone(),
            });
        };
        let typed = check_instance_method(&instance, method, scheme, body, program_env)?;
        typed_methods.push((method.clone(), typed));
    }
    Ok(TypedDecl::Instance {
        class: class.to_string(),
        head: instance.head,
        vars: instance.vars,
        context: instance.context,
        methods: typed_methods,
        doc: doc.map(str::to_string),
    })
}

/// Check the instances the `deriving` list of the data declaration `name`
/// asks for, built by `crate::derive::derive_instances` in the order `Eq`,
/// `Ord`, `Show`, and return their typed declarations.
///
/// The written list is validated first (`crate::derive::validate_deriving`).
/// Every type parameter must then have kind `*` (`param_kinds`). `Show` is
/// skipped while `SHOW_ALIAS` is absent (no string type, or a user class
/// owns `show`): nothing could call it then, and the prelude `Option` must
/// stay usable when the prelude `List` is shaken away. It is also skipped
/// when `show_allowed` is false: the string type is declared later in the
/// same program, so the synthetic `Show` class and the string constructors
/// would come after this declaration's dictionary.
fn check_derived_instances(
    name: &str,
    type_params: &[String],
    constructors: &[(String, Vec<crate::ast::TypeAnnotation>)],
    deriving: &[String],
    param_kinds: &[parlang_core::Kind],
    show_allowed: bool,
    program_env: &mut TypeEnv,
) -> Result<Vec<TypedDecl>, TypeError> {
    if deriving.is_empty() {
        return Ok(Vec::new());
    }
    crate::derive::validate_deriving(name, deriving)?;
    let higher = type_params
        .iter()
        .zip(param_kinds)
        .find(|(_, kind)| !kind.is_star());
    if let Some((param, kind)) = higher {
        return Err(TypeError::CannotDerive {
            class: deriving.join(", "),
            ty: name.to_string(),
            reason: format!("type parameter {param} has kind {kind}, not *"),
        });
    }
    let show_ready = show_allowed && program_env.methods.contains_key(SHOW_ALIAS);
    let classes: Vec<String> = deriving
        .iter()
        .filter(|class| show_ready || class.as_str() != SHOW_CLASS)
        .cloned()
        .collect();
    let instances = crate::derive::derive_instances(
        name,
        type_params,
        constructors,
        &classes,
        &program_env.strings,
    );
    let mut typed = Vec::with_capacity(instances.len());
    for instance in &instances {
        typed.push(check_instance_decl(
            &instance.class,
            &instance.context,
            &instance.head,
            &instance.methods,
            None,
            program_env,
        )?);
    }
    Ok(typed)
}

/// Run the final declaration pass, binding each top-level `let` and collecting
/// the typed declarations in source order.
///
/// `data_kinds` holds the kinds inferred for every top-level `data`
/// declaration before any `let` is inferred, so a nested type inside a `let`
/// value cannot change them. `infer_data_kinds` returns an entry for every
/// declaration, so the empty default below is not reached.
fn collect_typed_decls(
    program: &Program,
    program_env: &mut TypeEnv,
    data_kinds: &HashMap<String, Vec<parlang_core::Kind>>,
) -> Result<Vec<TypedDecl>, TypeError> {
    let mut decls = Vec::with_capacity(program.decls.len());
    // Position of the string type's declaration in this program, if any:
    // a data declaration before it cannot derive `Show`.
    let string_at = program.decls.iter().position(|decl| {
        matches!(decl, Decl::Data { constructors, .. }
            if constructors.iter().any(|(ctor, _)| *ctor == program_env.strings.cons))
    });
    for (index, decl) in program.decls.iter().enumerate() {
        match decl {
            Decl::Let {
                name,
                ty_ann,
                value,
                doc,
            } => {
                let (value, scheme) = infer_decl_let(name, ty_ann.as_ref(), value, program_env)?;
                decls.push(TypedDecl::Let {
                    name: name.clone(),
                    ty_ann: ty_ann.clone(),
                    scheme,
                    value: Box::new(value),
                    doc: doc.clone(),
                });
            }
            Decl::Data {
                name,
                type_params,
                constructors,
                deriving,
                doc,
            } => {
                let param_kinds = data_kinds.get(name).cloned().unwrap_or_default();
                let derived = check_derived_instances(
                    name,
                    type_params,
                    constructors,
                    deriving,
                    &param_kinds,
                    !matches!(string_at, Some(at) if at > index),
                    program_env,
                )?;
                decls.push(TypedDecl::Data {
                    name: name.clone(),
                    type_params: type_params.clone(),
                    param_kinds,
                    constructors: constructors.clone(),
                    doc: doc.clone(),
                });
                decls.extend(derived);
            }
            Decl::TypeAlias { name, ty_expr, doc } => decls.push(TypedDecl::TypeAlias {
                name: name.clone(),
                ty_expr: ty_expr.clone(),
                doc: doc.clone(),
            }),
            // Classes are checked in declaration order, like lets: a method is
            // not visible to declarations before its class.
            Decl::Class {
                name,
                param,
                superclasses,
                methods,
                doc,
            } => decls.push(check_class_decl(
                name,
                param,
                superclasses,
                methods,
                doc.as_deref(),
                program_env,
            )?),
            Decl::Instance {
                class,
                context,
                head,
                methods,
                doc,
            } => decls.push(check_instance_decl(
                class,
                context,
                head,
                methods,
                doc.as_deref(),
                program_env,
            )?),
            // Fixity declarations only affect parsing, the export list only
            // matters to the module resolver, and the declaration pre-scan in
            // typecheck_program_typed_with_env rejects every import.
            Decl::Fixity { .. } | Decl::Module { .. } | Decl::Import(_) => {}
        }
    }
    Ok(decls)
}

/// Type check a program, returning the fully resolved typed program AST.
///
/// # Errors
///
/// Returns a `TypeError` if a declaration or the trailing body fails to type-check.
pub fn typecheck_program_typed(program: &Program) -> Result<TypedProgram, TypeError> {
    let mut env = TypeEnv::new();
    typecheck_program_typed_with_env(program, &mut env)
}

/// Type check a top-level program and persist its declarations in `env` on success.
///
/// # Errors
///
/// Returns a `TypeError` if a declaration or the trailing body fails to type-check.
/// On error the bindings and tables of the supplied environment are
/// unchanged; only its shared fresh-variable counter may have advanced.
pub fn typecheck_program_with_env(program: &Program, env: &mut TypeEnv) -> Result<Type, TypeError> {
    Ok(typecheck_program_typed_with_env(program, env)?.ty)
}

/// Type check a top-level program, threading generalized declarations left to right.
///
/// # Errors
///
/// Returns a `TypeError` if a declaration or the trailing body fails to type-check.
pub fn typecheck_program(program: &Program) -> Result<Type, TypeError> {
    Ok(typecheck_program_typed(program)?.ty)
}

/// Infer the parameter kinds of every top-level `data` declaration as one
/// mutually recursive group, record them in `env`, and return them keyed by
/// type name.
fn define_program_data_kinds(
    program: &Program,
    env: &mut TypeEnv,
) -> Result<HashMap<String, Vec<parlang_core::Kind>>, TypeError> {
    let sigs: Vec<crate::kind_check::DataSig<'_>> = program
        .decls
        .iter()
        .filter_map(|decl| match decl {
            Decl::Data {
                name,
                type_params,
                constructors,
                ..
            } => Some(crate::kind_check::DataSig {
                name,
                params: type_params,
                ctors: constructors,
            }),
            _ => None,
        })
        .collect();
    let mut recorded = HashMap::new();
    for (name, kinds) in crate::kind_check::infer_data_kinds(env, &sigs)? {
        env.define_data_kinds(name.clone(), kinds.clone());
        recorded.insert(name, kinds);
    }
    Ok(recorded)
}

/// Type check a top-level program and persist its declarations in `env` on success,
/// returning the fully resolved typed program AST.
///
/// # Errors
///
/// Returns a `TypeError` if a declaration or the trailing body fails to type-check.
/// On error the bindings and tables of the supplied environment are
/// unchanged; only its shared fresh-variable counter may have advanced.
pub fn typecheck_program_typed_with_env(
    program: &Program,
    env: &mut TypeEnv,
) -> Result<TypedProgram, TypeError> {
    check_top_level_program(program, env, false).map(|(typed, _)| typed)
}

/// Type check a top-level program for program and REPL output (TM-8d) and
/// persist its declarations in `env` on success, like
/// [`typecheck_program_typed_with_env`]. A body whose type prints natively
/// (see [`crate::output::prints_natively`]) is checked as is; any other body
/// is checked as `$show body`, so the program's result is the `show` string
/// of the body. First-order type variables of such a body's type default to
/// `Unit` when every residual constraint on them is `Show`, `Eq` or `Ord`
/// (extended defaulting as in the GHC interpreter, applied to the output
/// only). Also returns the type of the body itself, before any defaulting
/// (`Int` without a body).
///
/// # Errors
///
/// The errors of [`typecheck_program_typed_with_env`]; `NoInstance` for a
/// body type without a `Show` instance (any type mentioning a function),
/// `NoStringType` when the program has no string type, and
/// `AmbiguousConstraint` for a residual constraint that blocks defaulting.
/// On error the bindings and tables of the supplied environment are
/// unchanged; only its shared fresh-variable counter may have advanced.
pub fn typecheck_program_output_with_env(
    program: &Program,
    env: &mut TypeEnv,
) -> Result<(TypedProgram, Type), TypeError> {
    check_top_level_program(program, env, true)
}

/// The shared body of [`typecheck_program_typed_with_env`] and, when
/// `output` is set, [`typecheck_program_output_with_env`]; also returns the
/// type of the body itself.
fn check_top_level_program(
    program: &Program,
    env: &mut TypeEnv,
    output: bool,
) -> Result<(TypedProgram, Type), TypeError> {
    let mut program_env = env.clone();
    program_env.wanted = Rc::default();
    program_env.method_uses = Rc::default();
    program_env.strings = program.strings.clone();

    let mut type_names = HashSet::new();
    let mut constructor_names = HashSet::new();
    let mut aliases = HashMap::new();

    for decl in &program.decls {
        match decl {
            Decl::Data {
                name, constructors, ..
            } => {
                check_not_builtin_type(name, constructors)?;
                if !type_names.insert(name.clone()) {
                    return Err(TypeError::DuplicateTypeName(name.clone()));
                }
                program_env.define_type_alias(name.clone(), Type::SumType(name.clone(), vec![]));
                for (constructor_name, _) in constructors {
                    if !constructor_names.insert(constructor_name.clone()) {
                        return Err(TypeError::DuplicateConstructor(constructor_name.clone()));
                    }
                }
            }
            Decl::TypeAlias { name, ty_expr, .. } => {
                check_not_builtin_type(name, &[])?;
                if !type_names.insert(name.clone()) {
                    return Err(TypeError::DuplicateTypeName(name.clone()));
                }
                aliases.insert(name.clone(), ty_expr.clone());
            }
            // Classes and instances are checked in declaration order by
            // `collect_typed_decls`.
            Decl::Let { .. }
            | Decl::Class { .. }
            | Decl::Instance { .. }
            | Decl::Fixity { .. }
            | Decl::Module { .. } => {}
            // The module loader links imports away before type checking, so
            // any import left here is an error (the parser places imports
            // before every other declaration).
            Decl::Import(import) => {
                return Err(TypeError::UnresolvedImport(import.path.clone()));
            }
        }
    }

    for name in aliases.keys() {
        let ty = resolve_program_type_alias(name, &aliases, &program_env, &mut Vec::new())?;
        program_env.define_type_alias(name.clone(), ty);
    }

    let expanded = expand_program_payload_aliases(program, &program_env);
    let program = &expanded;
    let data_kinds = define_program_data_kinds(program, &mut program_env)?;
    for decl in &program.decls {
        if let Decl::Data {
            name,
            type_params,
            constructors,
            ..
        } = decl
        {
            for (constructor_name, payload_types) in constructors {
                program_env.register_constructor(
                    constructor_name.clone(),
                    ConstructorInfo {
                        type_params: type_params.clone(),
                        payload_types: payload_types.clone(),
                        sum_type_name: name.clone(),
                    },
                );
            }
        }
    }

    refresh_show_method(&mut program_env);
    let decls = collect_typed_decls(program, &mut program_env, &data_kinds)?;

    let (typed_body, ty, body_constraints, shown) = if output {
        infer_output_body(program.body.as_ref(), &mut program_env)?
    } else {
        let (body, body_ty, constraints) =
            infer_program_body(program.body.as_ref(), &mut program_env)?;
        let shown = body_ty.clone();
        (body, body_ty, constraints, shown)
    };

    let method_uses = RefCell::take(&program_env.method_uses);
    *env = program_env;
    let typed = TypedProgram {
        decls,
        body: typed_body,
        ty,
        method_uses,
        body_constraints,
    };
    Ok((typed, shown))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_expr as parse;

    /// `src` parsed as a whole program.
    fn parsed(src: &str) -> Program {
        crate::parser::parse_program(src).expect("parses")
    }

    /// `src` after a string `List`, type checked for output.
    fn output_of(src: &str) -> Result<(TypedProgram, Type), TypeError> {
        let source = format!("data List a = Nil | Cons a (List a);\n{src}");
        typecheck_program_output_with_env(&parsed(&source), &mut TypeEnv::new())
    }

    /// Asserts that `err` displays as exactly `text`.
    fn check_display(err: &TypeError, text: &str) {
        assert_eq!(err.to_string(), text);
    }

    #[test]
    fn type_error_display_pins_core_texts() {
        check_display(
            &TypeError::FieldNotFound("z".into(), vec!["x".into()]),
            "Field 'z' not found. Available fields: [\"x\"]",
        );
        check_display(
            &TypeError::RecordExpected("Int".into()),
            "Expected record type, got Int",
        );
        check_display(
            &TypeError::RecordFieldMismatch,
            "Record types have different fields",
        );
        check_display(
            &TypeError::ConstructorArityMismatch("Cons".into(), 2, 1),
            "Constructor 'Cons' expects 2 arguments, but got 1",
        );
        check_display(
            &TypeError::TypeAliasCycle(vec!["A".into(), "B".into(), "A".into()]),
            "Type alias cycle detected: A -> B -> A",
        );
        check_display(
            &TypeError::TupleIndexOutOfBounds(3, 2),
            "Tuple index 3 out of bounds for tuple of arity 2",
        );
        check_display(
            &TypeError::TupleExpected("Int".into()),
            "Expected tuple type, got Int",
        );
        check_display(
            &TypeError::NonExhaustiveMatch {
                missing: vec!["A".into(), "B".into()],
            },
            "Non-exhaustive match: missing A, B",
        );
        check_display(
            &TypeError::TypeConstructorArityMismatch("List".into(), 1, 2),
            "Type constructor 'List' expects 1 type arguments, but got 2",
        );
        check_display(
            &TypeError::TypeAliasInDataPayload("Name".into()),
            "Type alias cannot be applied in a data payload: Name",
        );
        check_display(
            &TypeError::KindMismatch("Int".into(), "* -> *".into(), "*".into()),
            "Kind mismatch for Int: expected kind * -> *, found *",
        );
    }

    #[test]
    fn type_error_display_pins_class_texts() {
        check_display(
            &TypeError::DuplicateMethod("mappend".into()),
            "Duplicate class method: mappend",
        );
        check_display(
            &TypeError::MethodSignatureMissingClassParam {
                class: "Monoid".into(),
                method: "mempty".into(),
            },
            "Method 'mempty' of class Monoid does not mention the class parameter",
        );
        check_display(
            &TypeError::UnknownClass("Monoid".into()),
            "Unknown class: Monoid",
        );
        check_display(
            &TypeError::InvalidInstanceHead("Show (List Int)".into()),
            "Invalid instance head in Show (List Int): expected a type constructor applied to distinct type variables",
        );
        check_display(
            &TypeError::TypeSynonymInstance("Show Name".into()),
            "Type synonym in instance head: Show Name",
        );
        check_display(
            &TypeError::InvalidInstanceContext("Eq b".into()),
            "Instance context Eq b must constrain a type variable of the instance head",
        );
        check_display(
            &TypeError::InvalidSuperclassContext("Eq b".into()),
            "Superclass context Eq b must constrain the class parameter once",
        );
        check_display(
            &TypeError::UnknownInstanceMethod {
                instance: "Show Int".into(),
                method: "size".into(),
            },
            "Instance Show Int defines 'size', which is not a method of its class",
        );
        check_display(
            &TypeError::DuplicateInstanceMethod {
                instance: "Show Int".into(),
                method: "size".into(),
            },
            "Instance Show Int defines method 'size' more than once",
        );
        check_display(
            &TypeError::MissingInstanceMethod {
                instance: "Show Int".into(),
                method: "size".into(),
            },
            "Instance Show Int does not define method 'size'",
        );
        check_display(
            &TypeError::InstanceMethodTooSpecific {
                instance: "Show Int".into(),
                method: "size".into(),
            },
            "Method 'size' of instance Show Int is less polymorphic than its class signature",
        );
        check_display(
            &TypeError::UndeclaredTypeVariable {
                var: "b".into(),
                data: "Box".into(),
            },
            "Undeclared type variable b in data declaration Box",
        );
    }

    #[test]
    fn output_checks_native_bodies_unwrapped() {
        let (typed, shown) = output_of("(1, true)").expect("checks");
        assert_eq!(shown, Type::Tuple(vec![Type::Int, Type::Bool]));
        assert_eq!(typed.ty, shown);
    }

    #[test]
    fn output_shows_other_bodies_with_unit_defaults() {
        let string = Type::SumType("List".to_string(), vec![Type::Char]);
        let units = Type::SumType("List".to_string(), vec![Type::Unit]);
        let (typed, shown) = output_of("Nil").expect("checks");
        assert_eq!(typed.ty, string);
        let unwrapped = matches!(&shown, Type::SumType(name, args)
            if name == "List" && matches!(args.as_slice(), [Type::Var(_)]));
        assert!(unwrapped, "{shown}");
        let body = typed.body.as_ref().map(|body| &body.kind);
        let defaulted = matches!(body, Some(TypedExprKind::App(_, arg)) if arg.ty == units);
        assert!(defaulted);
    }

    #[test]
    fn output_keeps_show_ambiguity_and_rejects_unshowable_bodies() {
        let ambiguous = output_of("show Nil");
        assert!(matches!(ambiguous, Err(TypeError::AmbiguousConstraint(_))));
        let function = output_of("fun x -> x");
        assert!(matches!(function, Err(TypeError::NoInstance(_))));
        let bare = parsed("fun x -> x");
        let unshowable = typecheck_program_output_with_env(&bare, &mut TypeEnv::new());
        let no_instance =
            matches!(&unshowable, Err(TypeError::NoInstance(text)) if text.starts_with("Show"));
        assert!(no_instance);
        let int_list = "data IntList = Nil | Cons Int IntList;\n";
        let structured = parsed(&format!("{int_list}Cons 1 Nil"));
        let missing = typecheck_program_output_with_env(&structured, &mut TypeEnv::new());
        assert!(matches!(missing, Err(TypeError::NoStringType { .. })));
        let native = parsed(&format!("{int_list}1 + 2"));
        let checked = typecheck_program_output_with_env(&native, &mut TypeEnv::new());
        assert!(checked.is_ok());
    }

    #[test]
    fn has_constrained_bindings_sees_constrained_top_level_lets() {
        let mut env = TypeEnv::new();
        assert!(!env.has_constrained_bindings());
        let plain = crate::parser::parse_program("let id = fun x -> x;").unwrap();
        typecheck_program_typed_with_env(&plain, &mut env).unwrap();
        assert!(!env.has_constrained_bindings());
        let same = crate::parser::parse_program("let same = fun x -> fun y -> x == y;").unwrap();
        typecheck_program_typed_with_env(&same, &mut env).unwrap();
        assert!(env.has_constrained_bindings());
    }

    #[test]
    fn program_string_names_are_committed_only_on_success() {
        let names = crate::ast::StringNames {
            cons: "X".to_string(),
            nil: "Y".to_string(),
        };
        let mut env = TypeEnv::new();
        assert_eq!(env.strings(), &crate::ast::StringNames::default());
        let mut failing = crate::parser::parse_program("1 + true").unwrap();
        failing.strings = names.clone();
        assert!(typecheck_program_typed_with_env(&failing, &mut env).is_err());
        assert_eq!(env.strings(), &crate::ast::StringNames::default());
        let mut program = crate::parser::parse_program("1").unwrap();
        program.strings = names.clone();
        typecheck_program_typed_with_env(&program, &mut env).unwrap();
        assert_eq!(env.strings(), &names);
    }

    #[test]
    fn unify_var_app_binds_head_to_partial_data_type() {
        let applied = Type::VarApp(TypeVar(0), vec![Type::Var(TypeVar(1))]);
        let option_int = Type::SumType("Option".to_string(), vec![Type::Int]);
        let subst = unify(&applied, &option_int).unwrap();
        assert_eq!(apply_subst(&subst, &applied), option_int);
        let head = apply_subst(&subst, &Type::Var(TypeVar(0)));
        assert_eq!(head, Type::SumType("Option".to_string(), vec![]));
    }

    #[test]
    fn unify_var_app_with_longer_var_app_binds_prefix() {
        let short = Type::VarApp(TypeVar(0), vec![Type::Int]);
        let long = Type::VarApp(TypeVar(1), vec![Type::Bool, Type::Int]);
        let subst = unify(&long, &short).unwrap();
        assert_eq!(apply_subst(&subst, &short), apply_subst(&subst, &long));
    }

    #[test]
    fn unify_var_app_rejects_base_types_and_cycles() {
        let applied = Type::VarApp(TypeVar(0), vec![Type::Int]);
        assert!(unify(&applied, &Type::Int).is_err());
        let longer = Type::VarApp(TypeVar(0), vec![Type::Bool, Type::Int]);
        assert!(matches!(
            unify(&applied, &longer),
            Err(TypeError::OccursCheckFailed(..))
        ));
    }

    fn check_typed(source: &str) -> Result<crate::typed_ast::TypedExpr, TypeError> {
        let expr = parse(source).unwrap();
        typecheck_typed(&expr)
    }

    #[test]
    fn test_typed_literal_root() {
        let typed = check_typed("42").unwrap();
        assert_eq!(typed.ty, Type::Int);
        assert!(matches!(
            typed.kind,
            crate::typed_ast::TypedExprKind::Int(42)
        ));
    }

    #[test]
    fn test_typed_app_resolves_func_child() {
        // modelled on test_infer_application
        use crate::typed_ast::TypedExprKind as K;
        let typed = check_typed("(fun x -> x + 1) 41").unwrap();
        assert_eq!(typed.ty, Type::Int);
        let K::App(func, _arg) = &typed.kind else {
            panic!("expected App")
        };
        assert_eq!(func.ty, Type::Fun(Box::new(Type::Int), Box::new(Type::Int)));
    }

    #[test]
    fn test_typed_polymorphic_let_value_keeps_var() {
        // modelled on test_infer_identity (fun x -> x) inside a let
        use crate::typed_ast::TypedExprKind as K;
        let typed = check_typed("let id = fun x -> x in id 1").unwrap();
        assert_eq!(typed.ty, Type::Int);
        let K::Let(_, _, _, value, _) = &typed.kind else {
            panic!("expected Let")
        };
        let K::Fun(_, _, body) = &value.kind else {
            panic!("expected Fun value")
        };
        let Type::Fun(param, ret) = &value.ty else {
            panic!("expected Fun type")
        };
        assert!(matches!(**param, Type::Var(_)), "param should stay a Var");
        assert_eq!(**param, **ret);
        assert_eq!(body.ty, **ret);
    }

    fn check_program(source: &str) -> crate::typed_ast::TypedProgram {
        let program = crate::parser::parse_program(source).unwrap();
        typecheck_program_typed(&program).unwrap()
    }

    #[test]
    fn unresolved_import_is_a_type_error() {
        use crate::ast::{Decl, Expr, ImportDecl, ImportList, Program};
        let import = ImportDecl {
            path: "lib.par".to_string(),
            qualified: false,
            alias: None,
            items: ImportList::All,
        };
        let program = Program {
            decls: vec![Decl::Import(import)],
            body: Some(Expr::Int(1)),
            ..Program::default()
        };
        let Err(err) = typecheck_program_typed(&program) else {
            panic!("an unresolved import must not type-check");
        };
        assert_eq!(err, TypeError::UnresolvedImport("lib.par".to_string()));
        let expected = "unresolved import \"lib.par\": imports are linked by the module loader \
                        before type checking";
        assert_eq!(err.to_string(), expected);
    }

    #[test]
    fn module_header_is_ignored_by_the_typechecker() {
        use crate::ast::{Decl, ExportItem, Expr, ImportItem, Program};
        let exports = vec![ExportItem::Item(ImportItem::Value("x".to_string()))];
        let binding = Decl::Let {
            name: "x".to_string(),
            ty_ann: None,
            value: Expr::Int(1),
            doc: None,
        };
        let program = Program {
            decls: vec![Decl::Module { exports }, binding],
            body: Some(Expr::Var("x".to_string())),
            ..Program::default()
        };
        let Ok(typed) = typecheck_program_typed(&program) else {
            panic!("a module header must not affect type checking");
        };
        assert_eq!(typed.ty, Type::Int);
    }

    #[test]
    fn constructor_class_infers_higher_kinded_param() {
        let source = "class Container f where { empty : f Int; size : f Int -> Int };\n0";
        let program = check_program(source);
        let TypedDecl::Class {
            name,
            param_kind,
            methods,
            ..
        } = &program.decls[0]
        else {
            panic!("expected Class decl")
        };
        assert_eq!(name, "Container");
        let star = parlang_core::Kind::Star;
        assert_eq!(*param_kind, parlang_core::Kind::arrow(star.clone(), star));
        let (method, scheme) = &methods[0];
        assert_eq!(method, "empty");
        let param = scheme.vars[0].clone();
        assert_eq!(scheme.ty, Type::VarApp(param.clone(), vec![Type::Int]));
        let expected = Constraint {
            class: "Container".to_string(),
            args: vec![Type::Var(param)],
        };
        assert_eq!(scheme.constraints, vec![expected]);
        assert_eq!(methods[1].0, "size");
    }

    const ORD_CLASS: &str = "class Eq a => Leq a where { lte : a -> a -> Bool };\n";

    fn check_error(source: &str) -> Option<TypeError> {
        let program = crate::parser::parse_program(source).unwrap();
        typecheck_program_typed(&program).err()
    }

    #[test]
    fn superclass_context_is_recorded() {
        let program = check_program(&format!("{ORD_CLASS}0"));
        let TypedDecl::Class { superclasses, .. } = &program.decls[0] else {
            panic!("expected Class decl")
        };
        assert_eq!(superclasses, &vec!["Eq".to_string()]);
    }

    #[test]
    fn superclass_context_errors() {
        let unknown = check_error("class Nope a => Leq a where { lte : a -> a -> Bool };\n0");
        assert_eq!(unknown, Some(TypeError::UnknownClass("Nope".to_string())));
        let selfref = check_error("class Leq a => Leq a where { lte : a -> a -> Bool };\n0");
        assert_eq!(selfref, Some(TypeError::UnknownClass("Leq".to_string())));
        let other_var = check_error("class Eq b => Leq a where { lte : a -> a -> Bool };\n0");
        let expected = TypeError::InvalidSuperclassContext("Eq b".to_string());
        assert_eq!(other_var, Some(expected));
        let twice = check_error("class (Eq a, Eq a) => Leq a where { lte : a -> a -> Bool };\n0");
        let expected = TypeError::InvalidSuperclassContext("Eq a".to_string());
        assert_eq!(twice, Some(expected));
        let kind = check_error("class Eq f => Wrap f where { unwrap : f Int -> Int };\n0");
        let expected =
            TypeError::KindMismatch("f".to_string(), "*".to_string(), "* -> *".to_string());
        assert_eq!(kind, Some(expected));
    }

    #[test]
    fn instance_requires_superclass_instance() {
        let source = format!(
            "{ORD_CLASS}data Box a = Box a;\n\
             instance Leq (Box a) where {{ lte = fun x -> fun y -> true }};\n0"
        );
        let err = check_error(&source);
        assert!(
            matches!(&err, Some(TypeError::NoInstance(text)) if text.starts_with("Eq (Box")),
            "{err:?}"
        );
    }

    #[test]
    fn superclass_instance_must_come_first_in_source_order() {
        let source = format!(
            "{ORD_CLASS}data Box a = Box a;\n\
             instance Leq a => Leq (Box a) where {{ lte = fun x -> fun y -> true }};\n\
             instance Eq a => Eq (Box a) where {{ eq = fun x -> fun y -> true }};\n0"
        );
        let err = check_error(&source);
        assert!(
            matches!(&err, Some(TypeError::NoInstance(text)) if text.starts_with("Eq (Box")),
            "{err:?}"
        );
    }

    #[test]
    fn superclass_is_entailed_inside_instance_methods() {
        let source = format!(
            "{ORD_CLASS}data Box a = Box a;\n\
             instance Leq Int where {{ lte = fun x -> fun y -> x <= y }};\n\
             instance Eq a => Eq (Box a) where {{ eq = fun x -> fun y -> \
             (match x with | Box p -> (match y with | Box q -> eq p q)) }};\n\
             instance Leq a => Leq (Box a) where {{ lte = fun x -> fun y -> \
             (match x with | Box p -> (match y with | Box q -> \
             if eq p q then true else lte p q)) }};\n0"
        );
        assert_eq!(check_error(&source), None);
    }

    #[test]
    fn user_class_method_is_constrained_and_needs_an_instance() {
        let source = "class Describe a where { describe : a -> Int };\n\
                      let g = fun x -> describe x;\n0";
        let program = check_program(source);
        let TypedDecl::Let { scheme, .. } = &program.decls[1] else {
            panic!("expected Let decl")
        };
        assert_eq!(scheme.constraints.len(), 1);
        assert_eq!(scheme.constraints[0].class, "Describe");
        assert_eq!(program.method_uses, vec!["describe".to_string()]);
        let class = "class Describe a where { describe : a -> Int };\n";
        let applied = program_result(&format!("{class}describe 1"));
        assert_eq!(
            applied.map(|typed| typed.ty),
            Err(TypeError::NoInstance("Describe Int".to_string()))
        );
    }

    #[test]
    fn methods_are_visible_only_after_their_class() {
        let source = "let g = fun x -> describe x;\n\
                      class Describe a where { describe : a -> Int };\n0";
        assert_eq!(
            program_result(source).map(|typed| typed.ty),
            Err(TypeError::UnboundVariable("describe".to_string()))
        );
    }

    #[test]
    fn class_declaration_errors() {
        let missing = TypeError::MethodSignatureMissingClassParam {
            class: "C".to_string(),
            method: "m".to_string(),
        };
        let cases = [
            (
                "class Eq a where {};\n0",
                TypeError::DuplicateClass("Eq".to_string()),
            ),
            (
                "class C a where {};\nclass C b where {};\n0",
                TypeError::DuplicateClass("C".to_string()),
            ),
            (
                "class C a where { m : a };\nclass D b where { m : b };\n0",
                TypeError::DuplicateMethod("m".to_string()),
            ),
            (
                "class C a where { eq : a };\n0",
                TypeError::DuplicateMethod("eq".to_string()),
            ),
            ("class C a where { m : Int };\n0", missing),
        ];
        for (source, expected) in cases {
            assert_eq!(
                program_result(source).map(|typed| typed.ty),
                Err(expected),
                "{source}"
            );
        }
        let kinds = program_result("class C f where { m : f -> f Int };\n0");
        assert!(
            matches!(kinds, Err(TypeError::KindMismatch(..))),
            "{kinds:?}"
        );
    }

    #[test]
    fn test_typed_var_poly_instantiation_args() {
        use crate::typed_ast::TypedExprKind as K;
        let typed = check_typed("let id = fun x -> x in id 1").unwrap();
        let K::Let(.., body) = &typed.kind else {
            panic!("expected Let")
        };
        let K::App(func, _) = &body.kind else {
            panic!("expected App body")
        };
        let K::Var(name, args) = &func.kind else {
            panic!("expected Var func")
        };
        assert_eq!(name, "id");
        assert_eq!(args, &vec![Type::Int]);
    }

    #[test]
    fn test_typed_var_monomorphic_args_empty() {
        use crate::typed_ast::TypedExprKind as K;
        let typed = check_typed("(fun x -> x) 1").unwrap();
        let K::App(func, _) = &typed.kind else {
            panic!("expected App")
        };
        let K::Fun(_, _, body) = &func.kind else {
            panic!("expected Fun")
        };
        assert!(matches!(&body.kind, K::Var(n, args) if n == "x" && args.is_empty()));
        let typed = check_typed("let n = 1 in n").unwrap();
        let K::Let(.., body) = &typed.kind else {
            panic!("expected Let")
        };
        assert!(matches!(&body.kind, K::Var(n, args) if n == "n" && args.is_empty()));
    }

    #[test]
    fn test_typed_var_top_level_decl_args() {
        use crate::typed_ast::{TypedDecl, TypedExprKind as K};
        let program = check_program("let id = fun x -> x;\nid 'c'");
        let TypedDecl::Let { scheme, .. } = &program.decls[0] else {
            panic!("expected Let decl")
        };
        assert_eq!(scheme.vars.len(), 1);
        let body = program.body.unwrap();
        let K::App(func, _) = &body.kind else {
            panic!("expected App")
        };
        let K::Var(_, args) = &func.kind else {
            panic!("expected Var")
        };
        assert_eq!(args, &vec![Type::Char]);
    }

    /// A top-level `data` declaration carries its inferred parameter kinds.
    #[test]
    fn test_typed_data_decl_param_kinds() {
        use crate::typed_ast::TypedDecl;
        use parlang_core::Kind;
        let program = check_program("data Wrap f a = MkWrap (f a);\n1");
        let TypedDecl::Data { param_kinds, .. } = &program.decls[0] else {
            panic!("expected Data decl")
        };
        let expected = vec![Kind::arrow(Kind::Star, Kind::Star), Kind::Star];
        assert_eq!(param_kinds, &expected);
    }

    /// A nested same-name `data` in the body keeps the outer kinds intact.
    #[test]
    fn test_typed_type_def_kinds_survive_nested_redefinition() {
        use crate::typed_ast::TypedExprKind as K;
        use parlang_core::Kind;
        let typed = check_typed("data W f = MkW (f Int) in data W a = MkA a in 0").unwrap();
        let K::TypeDef {
            param_kinds, body, ..
        } = &typed.kind
        else {
            panic!("expected outer TypeDef")
        };
        assert_eq!(param_kinds, &vec![Kind::arrow(Kind::Star, Kind::Star)]);
        let K::TypeDef {
            param_kinds: inner, ..
        } = &body.kind
        else {
            panic!("expected inner TypeDef")
        };
        assert_eq!(inner, &vec![Kind::Star]);
    }

    #[test]
    fn test_typed_match_arm_bindings() {
        // tuple-pattern match: `match (1, 2) with | (a, b) -> a + b`
        use crate::typed_ast::TypedExprKind as K;
        let typed = check_typed("match (1, 2) with | (a, b) -> a + b").unwrap();
        let K::Match(_, arms) = &typed.kind else {
            panic!("expected Match")
        };
        assert!(!arms[0].bindings.is_empty());
        assert!(arms[0].bindings.iter().all(|(_, ty)| *ty == Type::Int));
    }

    #[test]
    fn test_typed_hidden_let_var_not_reissued() {
        // `(fun z -> 1 + (let f = fun x -> 2 in 3)) true`
        // Without a fresh-variable counter shared by every env clone, the hidden
        // `fun x -> 2` param var is reissued as the app's result var and then bound
        // to Int by the root subst, corrupting the inner let-value function's
        // parameter type.
        use crate::typed_ast::TypedExprKind as K;
        let typed = check_typed("(fun z -> 1 + (let f = fun x -> 2 in 3)) true").unwrap();
        let K::App(func, _arg) = &typed.kind else {
            panic!("expected App")
        };
        let K::Fun(_, _, body) = &func.kind else {
            panic!("expected Fun func")
        };
        let K::BinOp(_, _, right) = &body.kind else {
            panic!("expected BinOp body")
        };
        let K::Let(_, _, _, value, _) = &right.kind else {
            panic!("expected Let right")
        };
        let K::Fun(_, _, _) = &value.kind else {
            panic!("expected Fun value")
        };
        let Type::Fun(param, ret) = &value.ty else {
            panic!("expected Fun type")
        };
        assert!(matches!(**param, Type::Var(_)), "param should stay a Var");
        assert_eq!(**ret, Type::Int);
    }

    /// Walk `expr` and assert that every expression-level `Let` scheme
    /// quantifies exactly the free type vars of its resolved value type
    /// (valid for lets whose value captures no monomorphic outer variable).
    fn assert_closed_let_schemes(expr: &crate::typed_ast::TypedExpr) {
        use crate::typed_ast::TypedExprKind as K;
        match &expr.kind {
            K::Let(_, _, scheme, value, body) => {
                let vars: std::collections::HashSet<TypeVar> =
                    scheme.vars.iter().cloned().collect();
                assert_eq!(
                    free_type_vars(&value.ty),
                    vars,
                    "let scheme/value vars differ"
                );
                assert_closed_let_schemes(value);
                assert_closed_let_schemes(body);
            }
            K::Fun(_, _, inner) | K::Rec(_, inner) => assert_closed_let_schemes(inner),
            K::App(left, right) | K::BinOp(_, left, right) => {
                assert_closed_let_schemes(left);
                assert_closed_let_schemes(right);
            }
            _ => {}
        }
    }

    #[test]
    fn test_typed_let_scheme_one_var() {
        use crate::typed_ast::TypedExprKind as K;
        let typed = check_typed("let id = fun x -> x in id 1").unwrap();
        let K::Let(_, _, scheme, value, body) = &typed.kind else {
            panic!("expected Let")
        };
        assert_eq!(scheme.vars.len(), 1);
        let var = Type::Var(scheme.vars[0].clone());
        assert_eq!(value.ty, Type::Fun(Box::new(var.clone()), Box::new(var)));
        let K::App(func, _) = &body.kind else {
            panic!("expected App body")
        };
        let K::Var(_, args) = &func.kind else {
            panic!("expected Var func")
        };
        assert_eq!(args, &vec![Type::Int]);
    }

    #[test]
    fn test_typed_let_scheme_two_vars_args_order() {
        use crate::typed_ast::TypedExprKind as K;
        let typed = check_typed("let k = fun x -> fun y -> x in k 1 true").unwrap();
        let K::Let(_, _, scheme, _, body) = &typed.kind else {
            panic!("expected Let")
        };
        assert_eq!(scheme.vars.len(), 2);
        let Type::Fun(x_ty, _) = &scheme.ty else {
            panic!("expected Fun scheme")
        };
        let Type::Var(x_var) = &**x_ty else {
            panic!("expected Var param")
        };
        let pos_x = scheme.vars.iter().position(|v| v == x_var).unwrap();
        let K::App(inner, _) = &body.kind else {
            panic!("expected outer App")
        };
        let K::App(func, _) = &inner.kind else {
            panic!("expected inner App")
        };
        let K::Var(_, args) = &func.kind else {
            panic!("expected Var func")
        };
        assert_eq!(args.len(), 2);
        assert_eq!(args[pos_x], Type::Int);
        assert_eq!(args[1 - pos_x], Type::Bool);
    }

    #[test]
    fn test_typed_let_scheme_monomorphic() {
        use crate::typed_ast::TypedExprKind as K;
        let typed = check_typed("let n = 1 in n").unwrap();
        let K::Let(_, _, scheme, _, _) = &typed.kind else {
            panic!("expected Let")
        };
        assert!(scheme.vars.is_empty());
        assert_eq!(scheme.ty, Type::Int);
    }

    #[test]
    fn test_typed_let_schemes_match_value_vars() {
        let typed = check_typed("let id = fun x -> x in id 1").unwrap();
        assert_closed_let_schemes(&typed);
        let source = "let f = fun x -> let g = fun y -> y in g x in f 1";
        let typed = check_typed(source).unwrap();
        assert_closed_let_schemes(&typed);
    }

    #[test]
    fn test_typed_decl_scheme_matches_value_vars() {
        use crate::typed_ast::TypedDecl;
        let program = check_program("let id = fun x -> x;\nid 'c'");
        let TypedDecl::Let { scheme, value, .. } = &program.decls[0] else {
            panic!("expected Let decl")
        };
        assert_eq!(value.ty, scheme.ty);
        let vars: std::collections::HashSet<TypeVar> = scheme.vars.iter().cloned().collect();
        assert_eq!(free_type_vars(&value.ty), vars);
    }

    #[test]
    fn test_string_literal_without_list_decl_is_unknown_constructor() {
        // "ab" desugars to Cons 'a' (Cons 'b' Nil); with no `data List` it is rejected.
        let err = check_typed("\"ab\"");
        assert_eq!(err, Err(TypeError::UnknownConstructor("Cons".to_string())));
    }

    #[test]
    fn test_typed_constructor_pattern_types() {
        use crate::typed_ast::{TypedExprKind as K, TypedPatternKind as P};
        let program = check_program(
            "data Option a = Some a | None;\nmatch Some 1 with | Some n -> n | None -> 0",
        );
        let body = program.body.unwrap();
        let K::Match(_, arms) = &body.kind else {
            panic!("expected Match")
        };
        let option_int = Type::SumType("Option".to_string(), vec![Type::Int]);
        assert_eq!(arms[0].pattern.ty, option_int);
        let P::Constructor(name, subs) = &arms[0].pattern.kind else {
            panic!("expected Some pattern")
        };
        assert_eq!(name, "Some");
        assert_eq!(subs.len(), 1);
        assert!(matches!(&subs[0].kind, P::Var(n) if n == "n"));
        assert_eq!(subs[0].ty, Type::Int);
        assert_eq!(arms[1].pattern.ty, option_int);
        let P::Constructor(none_name, none_subs) = &arms[1].pattern.kind else {
            panic!("expected None pattern")
        };
        assert_eq!(none_name, "None");
        assert!(none_subs.is_empty());
    }

    #[test]
    fn test_typed_tuple_pattern_types() {
        use crate::typed_ast::{TypedExprKind as K, TypedPatternKind as P};
        let typed = check_typed("match (1, true) with | (a, _) -> a").unwrap();
        let K::Match(_, arms) = &typed.kind else {
            panic!("expected Match")
        };
        let pattern = &arms[0].pattern;
        assert_eq!(pattern.ty, Type::Tuple(vec![Type::Int, Type::Bool]));
        let P::Tuple(items) = &pattern.kind else {
            panic!("expected Tuple pattern")
        };
        assert!(matches!(&items[0].kind, P::Var(n) if n == "a"));
        assert_eq!(items[0].ty, Type::Int);
        assert!(matches!(items[1].kind, P::Wildcard));
        assert_eq!(items[1].ty, Type::Bool);
        let erased = Pattern::Tuple(vec![Pattern::Var("a".to_string()), Pattern::Wildcard]);
        assert_eq!(pattern.to_pattern(), erased);
    }

    #[test]
    fn test_typed_unit_pattern_type() {
        use crate::typed_ast::{TypedExprKind as K, TypedPatternKind as P};
        let typed = check_typed("match () with | () -> 1").unwrap();
        let K::Match(_, arms) = &typed.kind else {
            panic!("expected Match")
        };
        assert_eq!(arms[0].pattern.ty, Type::Unit);
        let P::Tuple(items) = &arms[0].pattern.kind else {
            panic!("expected unit Tuple pattern")
        };
        assert!(items.is_empty());
    }

    #[test]
    fn test_typed_literal_pattern_type() {
        use crate::typed_ast::{TypedExprKind as K, TypedPatternKind as P};
        let typed = check_typed("match 3 with | 0 -> 1 | _ -> 2").unwrap();
        let K::Match(_, arms) = &typed.kind else {
            panic!("expected Match")
        };
        assert!(matches!(arms[0].pattern.kind, P::Literal(Literal::Int(0))));
        assert_eq!(arms[0].pattern.ty, Type::Int);
        assert!(matches!(arms[1].pattern.kind, P::Wildcard));
        assert_eq!(arms[1].pattern.ty, Type::Int);
    }

    #[test]
    fn test_unknown_constructor_errors_before_args() {
        // The constructor is rejected before its arguments are inferred.
        let err = check_typed("Foo undefinedVar");
        assert_eq!(err, Err(TypeError::UnknownConstructor("Foo".to_string())));
    }

    #[test]
    fn test_constructor_args_do_not_share_app_result_vars() {
        // `f 1` and `g true` are independent applications inside constructor
        // arguments; their result types must be distinct type variables.
        let program = crate::parser::parse_program(
            "data Pair a b = Foo a b ; fun f -> fun g -> Foo (f 1) (g true)",
        )
        .unwrap();
        let ty = typecheck_program(&program).unwrap();
        let Type::Fun(f_ty, rest) = &ty else {
            panic!("expected Fun")
        };
        let Type::Fun(g_ty, _) = &**rest else {
            panic!("expected Fun for g")
        };
        let Type::Fun(_, f_ret) = &**f_ty else {
            panic!("expected f: Int -> _")
        };
        let Type::Fun(_, g_ret) = &**g_ty else {
            panic!("expected g: Bool -> _")
        };
        assert_ne!(
            f_ret, g_ret,
            "f and g must not share a result type variable"
        );
    }

    fn program_type(source: &str) -> Result<Type, TypeError> {
        let program = crate::parser::parse_program(source).unwrap();
        typecheck_program(&program)
    }

    #[test]
    fn test_constructor_rejects_heterogeneous_list() {
        let res = program_type("data List a = Nil | Cons a (List a) ; Cons 1 (Cons true Nil)");
        assert!(
            res.is_err(),
            "`Cons 1 (Cons true Nil)` must not typecheck: {res:?}"
        );
    }

    #[test]
    fn test_constructor_rejects_heterogeneous_list_via_function() {
        let res = program_type(
            "data List a = Nil | Cons a (List a) ; let g = fun x -> fun y -> Cons x (Cons y Nil) in g 1 true",
        );
        assert!(res.is_err(), "`g 1 true` must not typecheck: {res:?}");
    }

    #[test]
    fn test_constructor_threads_env_between_args() {
        let res = program_type(
            "data List a = Nil | Cons a (List a) ; fun x -> Cons (x + 1) (Cons (if x then 1 else 2) Nil)",
        );
        assert!(res.is_err(), "`x` cannot be both `Int` and `Bool`: {res:?}");
    }

    #[test]
    fn test_constructor_nested_payload_vars_unify() {
        let ty = program_type(
            "data List a = Nil | Cons a (List a) ; data Pair k v = Pair k v ; fun k -> fun v -> fun m -> Cons (Pair k v) (Cons (Pair k v) m)",
        )
        .unwrap();
        let Type::Fun(k_ty, after_k) = &ty else {
            panic!("expected Fun for k")
        };
        let Type::Fun(v_ty, after_v) = &**after_k else {
            panic!("expected Fun for v")
        };
        let Type::Fun(m_ty, ret) = &**after_v else {
            panic!("expected Fun for m")
        };
        assert_ne!(k_ty, v_ty, "`k` and `v` stay independent");
        let pair = Type::SumType("Pair".to_string(), vec![(**k_ty).clone(), (**v_ty).clone()]);
        let list = Type::SumType("List".to_string(), vec![pair]);
        assert_eq!(**m_ty, list);
        assert_eq!(**ret, list);
    }

    #[test]
    fn test_constructor_well_typed_nested_program_accepted() {
        let ty = program_type(
            "data List a = Nil | Cons a (List a) ; data Pair k v = Pair k v ; Cons (Pair 1 true) (Cons (Pair 2 false) Nil)",
        )
        .unwrap();
        let pair = Type::SumType("Pair".to_string(), vec![Type::Int, Type::Bool]);
        assert_eq!(ty, Type::SumType("List".to_string(), vec![pair]));
    }

    fn check(source: &str) -> Result<Type, TypeError> {
        let expr = parse(source).unwrap();
        typecheck(&expr)
    }

    #[test]
    fn test_infer_literals() {
        assert_eq!(check("42").unwrap(), Type::Int);
        assert_eq!(check("true").unwrap(), Type::Bool);
        assert_eq!(check("false").unwrap(), Type::Bool);
    }

    #[test]
    fn test_infer_arithmetic() {
        assert_eq!(check("1 + 2").unwrap(), Type::Int);
        assert_eq!(check("10 * 3").unwrap(), Type::Int);
        assert_eq!(check("20 - 5").unwrap(), Type::Int);
        assert_eq!(check("100 / 10").unwrap(), Type::Int);
    }

    #[test]
    fn test_infer_comparison() {
        assert_eq!(check("5 > 3").unwrap(), Type::Bool);
        assert_eq!(check("5 >= 3").unwrap(), Type::Bool);
        assert_eq!(check("5 < 3").unwrap(), Type::Bool);
        assert_eq!(check("5 <= 3").unwrap(), Type::Bool);
        assert_eq!(check("1 == 1").unwrap(), Type::Bool);
        assert_eq!(check("1 != 2").unwrap(), Type::Bool);
    }

    #[test]
    fn test_infer_if() {
        assert_eq!(check("if true then 1 else 2").unwrap(), Type::Int);
        assert_eq!(check("if 5 > 3 then 10 else 0").unwrap(), Type::Int);
        assert_eq!(check("if false then true else false").unwrap(), Type::Bool);
    }

    #[test]
    fn test_infer_function() {
        let ty = check("fun x -> x + 1").unwrap();
        assert!(matches!(ty, Type::Fun(_, _)));
        if let Type::Fun(arg, ret) = ty {
            assert_eq!(*arg, Type::Int);
            assert_eq!(*ret, Type::Int);
        }
    }

    #[test]
    fn test_infer_identity() {
        let ty = check("fun x -> x").unwrap();
        // Should infer: t0 -> t0 (some type variable)
        assert!(matches!(ty, Type::Fun(_, _)));
        if let Type::Fun(arg, ret) = ty {
            assert_eq!(arg, ret);
        }
    }

    #[test]
    fn test_infer_application() {
        assert_eq!(check("(fun x -> x + 1) 41").unwrap(), Type::Int);
    }

    #[test]
    fn test_infer_let_polymorphism() {
        // id should be polymorphic: forall a. a -> a
        let result = check("let id = fun x -> x in id 42");
        assert_eq!(result.unwrap(), Type::Int);

        let result = check("let id = fun x -> x in id true");
        assert_eq!(result.unwrap(), Type::Bool);
    }

    #[test]
    fn test_infer_let_polymorphism_multiple_uses() {
        // id is used at both Int and Bool types in the same expression
        let result = check("let id = fun x -> x in if id true then id 1 else id 2");
        assert_eq!(result.unwrap(), Type::Int);
    }

    #[test]
    fn test_error_type_mismatch() {
        assert!(check("1 + true").is_err());
        assert!(check("if 1 then 2 else 3").is_err());
        assert!(check("if true then 1 else false").is_err());
    }

    #[test]
    fn test_error_unbound_variable() {
        assert!(matches!(check("x + 1"), Err(TypeError::UnboundVariable(_))));
        assert!(matches!(check("y"), Err(TypeError::UnboundVariable(_))));
    }

    #[test]
    fn test_currying() {
        let ty = check("fun x -> fun y -> x + y").unwrap();
        // Should be: Int -> Int -> Int
        assert!(matches!(ty, Type::Fun(_, _)));
        if let Type::Fun(arg1, rest) = ty {
            assert_eq!(*arg1, Type::Int);
            assert!(matches!(*rest, Type::Fun(_, _)));
            if let Type::Fun(arg2, ret) = *rest {
                assert_eq!(*arg2, Type::Int);
                assert_eq!(*ret, Type::Int);
            }
        }
    }

    #[test]
    fn test_partial_application() {
        let ty = check("let add = fun x -> fun y -> x + y in add 5").unwrap();
        // Should be: Int -> Int
        assert!(matches!(ty, Type::Fun(_, _)));
        if let Type::Fun(arg, ret) = ty {
            assert_eq!(*arg, Type::Int);
            assert_eq!(*ret, Type::Int);
        }
    }

    #[test]
    fn test_complex_expression() {
        // Tests nested let, function application, and polymorphism
        let ty = check("let f = fun x -> x + 1 in let g = fun y -> y in g (f 10)").unwrap();
        assert_eq!(ty, Type::Int);
    }

    #[test]
    fn test_higher_order_function() {
        // apply: (a -> b) -> a -> b
        let ty = check("fun f -> fun x -> f x").unwrap();
        assert!(matches!(ty, Type::Fun(_, _)));
    }

    #[test]
    fn test_compose_functions() {
        // compose specialized to Int functions
        let ty = check("fun f -> fun g -> fun x -> f (g x)").unwrap();
        assert!(matches!(ty, Type::Fun(_, _)));
    }

    #[test]
    fn test_const_function() {
        // const: a -> b -> a
        let ty = check("fun x -> fun y -> x").unwrap();
        assert!(matches!(ty, Type::Fun(_, _)));
    }

    #[test]
    fn test_boolean_function() {
        let ty = check("fun x -> if x then 1 else 0").unwrap();
        assert!(matches!(ty, Type::Fun(_, _)));
        if let Type::Fun(arg, ret) = ty {
            assert_eq!(*arg, Type::Bool);
            assert_eq!(*ret, Type::Int);
        }
    }

    #[test]
    fn test_nested_if() {
        let ty = check("if true then (if false then 1 else 2) else 3").unwrap();
        assert_eq!(ty, Type::Int);
    }

    #[test]
    fn test_let_in_let() {
        let ty = check("let x = 10 in let y = 20 in x + y").unwrap();
        assert_eq!(ty, Type::Int);
    }

    #[test]
    fn test_equality_polymorphic() {
        // Equality should work on Int
        assert_eq!(check("1 == 2").unwrap(), Type::Bool);
        // Equality should work on Bool
        assert_eq!(check("true == false").unwrap(), Type::Bool);
    }

    #[test]
    fn test_rec_simple() {
        // Test that recursive functions are now supported
        let ty = check("rec f -> fun n -> if n == 0 then 1 else n").unwrap();
        assert_eq!(ty, Type::Fun(Box::new(Type::Int), Box::new(Type::Int)));
    }

    #[test]
    fn test_rec_factorial() {
        // Test factorial: rec f -> fun n -> if n == 0 then 1 else n * f (n - 1)
        let ty = check("rec f -> fun n -> if n == 0 then 1 else n * f (n - 1)").unwrap();
        assert_eq!(ty, Type::Fun(Box::new(Type::Int), Box::new(Type::Int)));
    }

    fn eq_constraint(ty: Type) -> Constraint {
        Constraint {
            class: "Eq".to_string(),
            args: vec![ty],
        }
    }

    #[test]
    fn reduce_discharges_builtin_eq_instances() {
        let env = TypeEnv::new();
        let wanted = vec![
            eq_constraint(Type::Int),
            eq_constraint(Type::Bool),
            eq_constraint(Type::Char),
            eq_constraint(Type::Float),
        ];
        assert_eq!(env.reduce_constraints(wanted, &HashMap::new()), Ok(vec![]));
    }

    #[test]
    fn reduce_rejects_types_without_instance() {
        let env = TypeEnv::new();
        let list = Type::SumType("List".to_string(), vec![Type::Int]);
        let err = env
            .reduce_constraints(vec![eq_constraint(list)], &HashMap::new())
            .unwrap_err();
        assert_eq!(err, TypeError::NoInstance("Eq (List Int)".to_string()));
        assert_eq!(err.to_string(), "no instance for Eq (List Int)");
        let function = Type::Fun(Box::new(Type::Int), Box::new(Type::Int));
        let others = [
            Type::Record(HashMap::new()),
            Type::Tuple(vec![Type::Int, function.clone()]),
            function,
        ];
        for ty in others {
            let result = env.reduce_constraints(vec![eq_constraint(ty)], &HashMap::new());
            assert!(matches!(result, Err(TypeError::NoInstance(_))));
        }
        for ty in [Type::Unit, Type::Tuple(vec![Type::Int, Type::Int])] {
            let result = env.reduce_constraints(vec![eq_constraint(ty)], &HashMap::new());
            assert_eq!(result, Ok(vec![]));
        }
    }

    #[test]
    fn reduce_defers_variables_applies_subst_and_dedups() {
        let env = TypeEnv::new();
        let wanted = vec![
            eq_constraint(Type::Var(TypeVar(0))),
            eq_constraint(Type::Var(TypeVar(0))),
            eq_constraint(Type::VarApp(TypeVar(1), vec![Type::Int])),
        ];
        let expected = vec![
            eq_constraint(Type::Var(TypeVar(0))),
            eq_constraint(Type::VarApp(TypeVar(1), vec![Type::Int])),
        ];
        assert_eq!(
            env.reduce_constraints(wanted, &HashMap::new()),
            Ok(expected)
        );
        let subst: Substitution = [(TypeVar(2), Type::Char)].into_iter().collect();
        let resolved = vec![eq_constraint(Type::Var(TypeVar(2)))];
        assert_eq!(env.reduce_constraints(resolved, &subst), Ok(vec![]));
    }

    #[test]
    fn last_binding_of_a_name_is_visible() {
        let mut env = TypeEnv::new();
        env.bind("x".to_string(), TypeScheme::mono(Type::Int));
        let mut local = env.extend("x".to_string(), Type::Bool);
        assert_eq!(
            local.binding_scheme("x"),
            Some(&TypeScheme::mono(Type::Bool))
        );
        assert_eq!(env.binding_scheme("x"), Some(&TypeScheme::mono(Type::Int)));
        local.bind("x".to_string(), TypeScheme::mono(Type::Char));
        assert_eq!(local.lookup("x"), Some(Type::Char));
        assert_eq!(env.lookup("x"), Some(Type::Int));
    }

    #[test]
    fn open_top_level_scheme_is_free_unless_shadowed() {
        let mut env = TypeEnv::new();
        env.bind("x".to_string(), TypeScheme::mono(Type::Var(TypeVar(0))));
        assert!(env.top_level_free.contains(&TypeVar(0)));
        assert!(env.free_vars().contains(&TypeVar(0)));
        let local = env.extend("x".to_string(), Type::Int);
        assert!(local.free_vars().is_empty());
    }

    #[test]
    fn substitution_on_locals_keeps_top_level_tables_shared() {
        let mut env = TypeEnv::new();
        let id_ty = Type::Fun(
            Box::new(Type::Var(TypeVar(5))),
            Box::new(Type::Var(TypeVar(5))),
        );
        env.bind("id".to_string(), TypeScheme::poly(vec![TypeVar(5)], id_ty));
        assert!(env.top_level_vars.contains(&TypeVar(5)));
        assert!(env.top_level_free.is_empty());
        let mut local = env.extend("open".to_string(), Type::Var(TypeVar(0)));
        let subst: Substitution = HashMap::from([(TypeVar(0), Type::Bool)]);
        apply_subst_env(&subst, &mut local);
        assert!(Rc::ptr_eq(&env.bindings, &local.bindings));
        assert!(Rc::ptr_eq(&env.top_level_vars, &local.top_level_vars));
        assert!(Rc::ptr_eq(&env.top_level_free, &local.top_level_free));
        assert_eq!(local.lookup("open"), Some(Type::Bool));
    }

    #[test]
    fn substitution_on_top_level_recomputes_the_caches() {
        let mut env = TypeEnv::new();
        env.bind("x".to_string(), TypeScheme::mono(Type::Var(TypeVar(0))));
        let subst: Substitution = HashMap::from([(TypeVar(0), Type::Int)]);
        apply_subst_env(&subst, &mut env);
        assert!(!env.top_level_vars.contains(&TypeVar(0)));
        assert!(!env.top_level_free.contains(&TypeVar(0)));
        assert!(env.free_vars().is_empty());
        assert_eq!(env.lookup("x"), Some(Type::Int));
    }

    #[test]
    fn wanted_accumulator_is_shared_by_clones() {
        let env = TypeEnv::new();
        let mark = env.wanted_mark();
        let shared = env.clone();
        shared.want(eq_constraint(Type::Var(TypeVar(0))));
        assert_eq!(
            env.take_wanted_since(mark),
            vec![eq_constraint(Type::Var(TypeVar(0)))]
        );
        assert!(env.take_wanted_since(0).is_empty());
    }

    #[test]
    fn check_no_residual_accepts_body_vars_only() {
        let env = TypeEnv::new();
        let body_ty = Type::Fun(Box::new(Type::Var(TypeVar(0))), Box::new(Type::Bool));
        env.want(eq_constraint(Type::Var(TypeVar(0))));
        let accepted = check_no_residual(&env, &HashMap::new(), Some(&body_ty));
        assert!(matches!(accepted.as_deref(), Ok([only]) if only.class == "Eq"));
        env.want(eq_constraint(Type::Var(TypeVar(1))));
        assert_eq!(
            check_no_residual(&env, &HashMap::new(), Some(&body_ty)),
            Err(TypeError::AmbiguousConstraint("Eq t1".to_string()))
        );
        env.want(eq_constraint(Type::Var(TypeVar(0))));
        assert_eq!(
            check_no_residual(&env, &HashMap::new(), None),
            Err(TypeError::AmbiguousConstraint("Eq t0".to_string()))
        );
    }

    #[test]
    fn program_body_residual_constraints_are_recorded() {
        let open = check_program("let same = fun x -> fun y -> x == y; same");
        assert_eq!(open.body_constraints.len(), 1);
        assert_eq!(open.body_constraints[0].class, "Eq");
        let closed = check_program("let same = fun x -> fun y -> x == y; same 1 2");
        assert!(closed.body_constraints.is_empty());
        let no_body = check_program("let one = 1;");
        assert!(no_body.body_constraints.is_empty());
    }

    #[test]
    fn generalize_constrained_quantifies_defers_and_rejects() {
        let mut env = TypeEnv::new();
        let param = Type::Var(TypeVar(0));
        let fun_ty = Type::Fun(Box::new(param.clone()), Box::new(Type::Bool));
        let scheme = env
            .generalize_constrained(&fun_ty, vec![eq_constraint(param)], &HashMap::new())
            .unwrap();
        assert_eq!(scheme.to_string(), "forall t0. Eq t0 => t0 -> Bool");

        env.bind("x".to_string(), TypeScheme::mono(Type::Var(TypeVar(1))));
        let deferred = vec![eq_constraint(Type::Var(TypeVar(1)))];
        let mono = env
            .generalize_constrained(&Type::Bool, deferred, &HashMap::new())
            .unwrap();
        assert!(mono.constraints.is_empty());
        assert_eq!(
            env.take_wanted_since(0),
            vec![eq_constraint(Type::Var(TypeVar(1)))]
        );

        let lost = vec![eq_constraint(Type::Var(TypeVar(2)))];
        assert_eq!(
            env.generalize_constrained(&Type::Bool, lost, &HashMap::new()),
            Err(TypeError::AmbiguousConstraint("Eq t2".to_string()))
        );
    }

    #[test]
    fn instance_context_is_reduced_through_a_worklist() {
        let mut env = TypeEnv::new();
        let elem = TypeVar(50);
        let eq_of = |ty: Type| Constraint {
            class: "Eq".to_string(),
            args: vec![ty],
        };
        let list_of = |ty: Type| Type::SumType("L".to_string(), vec![ty]);
        let instance = InstanceInfo {
            head: list_of(Type::Var(elem.clone())),
            context: vec![eq_of(Type::Var(elem))],
        };
        std::rc::Rc::make_mut(&mut env.instances)
            .entry("Eq".to_string())
            .or_default()
            .push(instance);
        let nested = vec![eq_of(list_of(list_of(Type::Int)))];
        assert_eq!(
            env.reduce_constraints(nested, &HashMap::new()),
            Ok(Vec::new())
        );
        let open = vec![eq_of(list_of(Type::Var(TypeVar(7))))];
        assert_eq!(
            env.reduce_constraints(open, &HashMap::new()),
            Ok(vec![eq_of(Type::Var(TypeVar(7)))])
        );
        let function = Type::Fun(Box::new(Type::Int), Box::new(Type::Int));
        let unsolvable = vec![eq_of(list_of(function))];
        assert!(matches!(
            env.reduce_constraints(unsolvable, &HashMap::new()),
            Err(TypeError::NoInstance(_))
        ));
    }

    fn program_result(source: &str) -> Result<crate::typed_ast::TypedProgram, TypeError> {
        let program = crate::parser::parse_program(source).unwrap();
        typecheck_program_typed(&program)
    }

    #[test]
    fn builtin_eq_class_is_seeded() {
        let env = TypeEnv::new();
        let class = env.class_info("Eq").unwrap();
        assert_eq!(class.param_kind, parlang_core::Kind::Star);
        assert_eq!(class.methods.len(), 1);
        let method = env.method_info("eq").unwrap();
        assert_eq!(method.class, "Eq");
        assert_eq!(
            method.scheme.to_string(),
            "forall t0. Eq t0 => t0 -> t0 -> Bool"
        );
    }

    #[test]
    fn builtin_ord_class_is_seeded() {
        let env = TypeEnv::new();
        let class = env.class_info("Ord").unwrap();
        assert_eq!(class.superclasses, vec!["Eq".to_string()]);
        assert_eq!(class.methods.len(), 1);
        let method = env.method_info("compare").unwrap();
        assert_eq!(method.class, "Ord");
        let param = Type::Var(method.scheme.vars[0].clone());
        let expected = Type::Fun(
            Box::new(param.clone()),
            Box::new(Type::Fun(Box::new(param), Box::new(ordering_type()))),
        );
        assert_eq!(method.scheme.ty, expected);
    }

    #[test]
    fn ordering_operators_are_ord_constrained() {
        let program = check_program("let lt = fun a -> fun b -> a < b;\n0");
        let TypedDecl::Let { scheme, .. } = &program.decls[0] else {
            panic!("expected Let decl")
        };
        assert_eq!(scheme.vars.len(), 1);
        assert_eq!(scheme.constraints.len(), 1);
        assert_eq!(scheme.constraints[0].class, "Ord");
        let param = Type::Var(scheme.vars[0].clone());
        let expected = Type::Fun(
            Box::new(param.clone()),
            Box::new(Type::Fun(Box::new(param), Box::new(Type::Bool))),
        );
        assert_eq!(scheme.ty, expected);
        for source in ["1 < 2", "'a' <= 'b'", "1.5 > 2.5", "3 >= 3"] {
            assert_eq!(check_program(source).ty, Type::Bool, "{source}");
        }
        assert_eq!(
            program_result("true < false").map(|typed| typed.ty),
            Err(TypeError::NoInstance("Ord Bool".to_string()))
        );
        let ambiguous = program_result("(fun x -> 1) (fun a -> fun b -> a < b)");
        assert!(
            matches!(&ambiguous, Err(TypeError::AmbiguousConstraint(text)) if text.starts_with("Ord ")),
            "{ambiguous:?}"
        );
    }

    #[test]
    fn compare_returns_the_builtin_ordering() {
        let program = check_program("compare 1 2");
        assert_eq!(program.ty, ordering_type());
        assert_eq!(program.method_uses, vec!["compare".to_string()]);
        let exhaustive = check_program("match compare 'a' 'b' with | LT -> 1 | EQ -> 2 | GT -> 3");
        assert_eq!(exhaustive.ty, Type::Int);
        let missing = program_result("match compare 1 2 with | LT -> 1 | EQ -> 2");
        assert!(
            matches!(&missing, Err(TypeError::NonExhaustiveMatch { .. })),
            "{missing:?}"
        );
        let flip = check_program(
            "let flip = fun (o : Ordering) -> (match o with | LT -> GT | EQ -> EQ | GT -> LT);\nflip LT",
        );
        assert_eq!(flip.ty, ordering_type());
        // TM-8c seeds built-in `Eq Ordering` and `Ord Ordering` instances.
        assert_eq!(
            program_result("compare 1 2 == LT").map(|typed| typed.ty),
            Ok(Type::Bool)
        );
        assert_eq!(
            program_result("compare LT GT").map(|typed| typed.ty),
            Ok(ordering_type())
        );
    }

    #[test]
    fn builtin_ord_names_are_reserved_but_compare_shadows() {
        let cases = [
            (
                "data Ordering = Less | More;\n0",
                TypeError::DuplicateTypeName("Ordering".to_string()),
            ),
            (
                "data Cmp = LT | Other;\n0",
                TypeError::DuplicateConstructor("LT".to_string()),
            ),
            (
                "type Ordering = Int in 0",
                TypeError::DuplicateTypeName("Ordering".to_string()),
            ),
            (
                "class Ord a where { lte : a -> a -> Bool };\n0",
                TypeError::DuplicateClass("Ord".to_string()),
            ),
            (
                "class C a where { compare : a };\n0",
                TypeError::DuplicateMethod("compare".to_string()),
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(
                program_result(source).map(|typed| typed.ty),
                Err(expected),
                "{source}"
            );
        }
        let shadowed = check_program("let compare = fun x -> x + 1;\ncompare 2");
        assert_eq!(shadowed.ty, Type::Int);
        assert!(shadowed.method_uses.is_empty());
    }

    #[test]
    fn hidden_method_aliases_track_the_builtin_methods() {
        let env = TypeEnv::new();
        assert_eq!(
            env.method_info(COMPARE_ALIAS).cloned(),
            env.method_info("compare").cloned()
        );
        assert!(env.method_info(SHOW_ALIAS).is_none());
        let mut with_strings = TypeEnv::new();
        let program = crate::parser::parse_program(&format!("{STRING_LIST}0")).unwrap();
        typecheck_program_typed_with_env(&program, &mut with_strings).unwrap();
        assert!(with_strings.method_info(SHOW_ALIAS).is_some());
        assert_eq!(
            with_strings.method_info(SHOW_ALIAS).cloned(),
            with_strings.method_info("show").cloned()
        );
        assert_eq!(method_field(SHOW_ALIAS), "show");
        assert_eq!(method_field(COMPARE_ALIAS), "compare");
        assert_eq!(method_field("eq"), "eq");
    }

    /// Declares the `List` type string literals have.
    const STRING_LIST: &str = "data List a = Nil | Cons a (List a);\n";

    /// The string type of programs starting with `STRING_LIST`.
    fn list_char() -> Type {
        Type::SumType("List".to_string(), vec![Type::Char])
    }

    #[test]
    fn deriving_checks_instances_in_canonical_order() {
        let source = format!(
            "{STRING_LIST}data T a = A | B a (T a) deriving (Show, Eq, Ord);\n(B 1 A == A, compare A (B 2 A), show (B 1 A))"
        );
        let program = check_program(&source);
        let expected = Type::Tuple(vec![Type::Bool, ordering_type(), list_char()]);
        assert_eq!(program.ty, expected);
        let classes: Vec<&str> = program
            .decls
            .iter()
            .filter_map(|decl| match decl {
                TypedDecl::Instance { class, .. } => Some(class.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(classes, vec!["Eq", "Ord", "Show"]);
        let no_strings = check_program("data C = R | G deriving (Eq, Show);\nR == G");
        assert_eq!(no_strings.ty, Type::Bool);
        let derived = no_strings
            .decls
            .iter()
            .filter(|decl| matches!(decl, TypedDecl::Instance { .. }))
            .count();
        assert_eq!(derived, 1);
        let ordering_field =
            check_program("data Ev = Ev Ordering deriving (Eq, Ord);\nEv LT < Ev GT");
        assert_eq!(ordering_field.ty, Type::Bool);
    }

    #[test]
    fn deriving_rejects_what_it_cannot_derive() {
        let cannot = |class: &str, ty: &str, reason: &str| TypeError::CannotDerive {
            class: class.to_string(),
            ty: ty.to_string(),
            reason: reason.to_string(),
        };
        let cases = [
            (
                "data C = R deriving (Functor);\n0",
                cannot("Functor", "C", "only Eq, Ord and Show can be derived"),
            ),
            (
                "data C = R deriving (Eq, Ord, Eq);\n0",
                cannot("Eq", "C", "the class is listed more than once"),
            ),
            (
                "data C = R deriving (Show, Show);\n0",
                cannot("Show", "C", "the class is listed more than once"),
            ),
            (
                "data W f = MkW (f Int) deriving Functor;\n0",
                cannot("Functor", "W", "only Eq, Ord and Show can be derived"),
            ),
            (
                "data W f = MkW (f Int) deriving Eq;\n0",
                cannot("Eq", "W", "type parameter f has kind * -> *, not *"),
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(
                program_result(source).map(|typed| typed.ty),
                Err(expected),
                "{source}"
            );
        }
        let text = cannot("Eq", "W", "a reason").to_string();
        assert_eq!(text, "cannot derive Eq for W: a reason");
        assert_eq!(
            program_result("data C = R | G deriving Ord;\n0").map(|typed| typed.ty),
            Err(TypeError::NoInstance("Eq C".to_string()))
        );
        assert_eq!(
            program_result("data P = P Bool deriving (Eq, Ord);\n0").map(|typed| typed.ty),
            Err(TypeError::NoInstance("Ord Bool".to_string()))
        );
        let function_field = program_result("data F = MkF (Int -> Int) deriving Eq;\n0");
        assert!(
            matches!(function_field, Err(TypeError::NoInstance(_))),
            "{function_field:?}"
        );
    }

    #[test]
    fn deriving_show_waits_for_the_string_type() {
        let instances = |source: &str| {
            check_program(source)
                .decls
                .iter()
                .filter(|decl| matches!(decl, TypedDecl::Instance { .. }))
                .count()
        };
        let before = format!("data Opt a = No | So a deriving (Eq, Show);\n{STRING_LIST}0");
        assert_eq!(instances(&before), 1);
        let after = format!("{STRING_LIST}data Opt a = No | So a deriving (Eq, Show);\n0");
        assert_eq!(instances(&after), 2);
    }

    #[test]
    fn builtin_show_is_typed_at_the_string_type() {
        let sources = [
            "show 42",
            "show 1.5",
            "show 'a'",
            "show true",
            "show (compare 1 2)",
            "show ()",
        ];
        for source in sources {
            let program = check_program(&format!("{STRING_LIST}{source}"));
            assert_eq!(program.ty, list_char(), "{source}");
            assert_eq!(
                program.method_uses.first().map(String::as_str),
                Some("show"),
                "{source}"
            );
        }
        let poly = [STRING_LIST, "let f = fun x -> show x;\n(f 1, f true)"].concat();
        let pair = Type::Tuple(vec![list_char(), list_char()]);
        assert_eq!(check_program(&poly).ty, pair);
    }

    #[test]
    fn builtin_show_rejects_functions_and_needs_a_string_type() {
        let function = program_result(&format!("{STRING_LIST}show (fun x -> x)"));
        assert!(
            matches!(&function, Err(TypeError::NoInstance(text)) if text.starts_with("Show ")),
            "{function:?}"
        );
        let missing = program_result("show 42").map(|typed| typed.ty);
        let expected = TypeError::NoStringType {
            cons: "Cons".to_string(),
            nil: "Nil".to_string(),
        };
        assert_eq!(missing, Err(expected));
        let flat = program_result("data Str = Nil | Cons Char Str;\nshow 1").map(|typed| typed.ty);
        assert!(
            matches!(flat, Err(TypeError::NoStringType { .. })),
            "{flat:?}"
        );
    }

    #[test]
    fn builtin_show_class_is_reserved_and_show_shadows() {
        let duplicate =
            program_result("class Show a where { display : a -> Int };\n0").map(|typed| typed.ty);
        assert_eq!(
            duplicate,
            Err(TypeError::DuplicateClass("Show".to_string()))
        );
        let method_src = [STRING_LIST, "class C a where { show : a -> Int };\n0"].concat();
        let method = program_result(&method_src).map(|typed| typed.ty);
        assert_eq!(method, Err(TypeError::DuplicateMethod("show".to_string())));
        for prefix in ["", STRING_LIST] {
            let shadowed = check_program(&format!("{prefix}let show = fun x -> x + 1;\nshow 2"));
            assert_eq!(shadowed.ty, Type::Int, "{prefix}");
            assert!(shadowed.method_uses.is_empty(), "{prefix}");
        }
    }

    #[test]
    fn user_show_instances_check_against_the_string_type() {
        let source = [
            STRING_LIST,
            "data Color = Red | Green;\ninstance Show Color where { show = fun c -> (match c with | Red -> \"Red\" | Green -> \"Green\") };\nshow Red",
        ]
        .concat();
        assert_eq!(check_program(&source).ty, list_char());
        let wrong = [
            STRING_LIST,
            "data Color = Red;\ninstance Show Color where { show = fun c -> 1 };\n0",
        ]
        .concat();
        assert!(program_result(&wrong).is_err());
    }

    #[test]
    fn show_method_follows_the_string_type_across_programs() {
        let mut env = TypeEnv::new();
        let without = crate::parser::parse_program("show 1").unwrap();
        let first = typecheck_program_typed_with_env(&without, &mut env);
        assert!(
            matches!(first, Err(TypeError::NoStringType { .. })),
            "{first:?}"
        );
        let with_list = crate::parser::parse_program(&format!("{STRING_LIST}0")).unwrap();
        typecheck_program_typed_with_env(&with_list, &mut env).unwrap();
        let later = crate::parser::parse_program("show 1").unwrap();
        let typed = typecheck_program_typed_with_env(&later, &mut env).unwrap();
        assert_eq!(typed.ty, list_char());
    }

    #[test]
    fn builtin_show_covers_lists_of_showable_elements() {
        let sources = [
            "show \"hi\"",
            "show (Cons 1 (Cons 2 Nil))",
            "show (Cons (Cons 1 Nil) Nil)",
            "show (Cons \"a\" (Cons \"b\" Nil))",
            "let f = fun x -> show (Cons x Nil);\nf 1",
            "let g = fun xs -> show xs;\ng (Cons true Nil)",
        ];
        for source in sources {
            let program = check_program(&format!("{STRING_LIST}{source}"));
            assert_eq!(program.ty, list_char(), "{source}");
        }
        let function = program_result(&format!("{STRING_LIST}show (Cons (fun x -> x) Nil)"));
        assert!(
            matches!(&function, Err(TypeError::NoInstance(text)) if text.starts_with("Show ")),
            "{function:?}"
        );
        let empty = program_result(&format!("{STRING_LIST}show Nil"));
        assert!(
            matches!(empty, Err(TypeError::AmbiguousConstraint(_))),
            "{empty:?}"
        );
    }

    #[test]
    fn builtin_show_list_instance_is_reserved_for_the_string_owner() {
        let duplicate = [
            STRING_LIST,
            "instance Show (List a) where { show = fun xs -> \"list\" };\n0",
        ]
        .concat();
        let result = program_result(&duplicate);
        assert!(
            matches!(result, Err(TypeError::DuplicateInstance(_))),
            "{result:?}"
        );
        let own = [
            STRING_LIST,
            "data Seq a = Empty | More a (Seq a);\ninstance Show (Seq a) where { show = fun xs -> \"seq\" };\nshow (More 1 Empty)",
        ]
        .concat();
        assert_eq!(check_program(&own).ty, list_char());
    }

    #[test]
    fn show_list_instance_follows_the_string_owner() {
        let mut env = TypeEnv::new();
        let first_src = format!("{STRING_LIST}let xs = Cons 1 Nil;\nshow xs");
        let first = crate::parser::parse_program(&first_src).unwrap();
        typecheck_program_typed_with_env(&first, &mut env).unwrap();
        assert_eq!(env.show_list_owner(), Some("List"));
        let moved = crate::parser::parse_program("data Seq a = Nil | Cons a (Seq a);\n0").unwrap();
        typecheck_program_typed_with_env(&moved, &mut env).unwrap();
        assert_eq!(env.show_list_owner(), Some("Seq"));
        let stale = crate::parser::parse_program("show xs").unwrap();
        let result = typecheck_program_typed_with_env(&stale, &mut env);
        assert!(
            matches!(&result, Err(TypeError::NoInstance(text)) if text.starts_with("Show ")),
            "{result:?}"
        );
        let fresh = crate::parser::parse_program("show \"ab\"").unwrap();
        let typed = typecheck_program_typed_with_env(&fresh, &mut env).unwrap();
        assert_eq!(typed.ty, Type::SumType("Seq".to_string(), vec![Type::Char]));
    }

    #[test]
    fn user_show_instance_blocks_seeding_for_a_later_owner() {
        let mut env = TypeEnv::new();
        let first_src = [
            STRING_LIST,
            "data Seq a = Empty | More a (Seq a);\ninstance Show (Seq a) where { show = fun xs -> \"seq\" };\n0",
        ]
        .concat();
        let first = crate::parser::parse_program(&first_src).unwrap();
        typecheck_program_typed_with_env(&first, &mut env).unwrap();
        assert_eq!(env.show_list_owner(), Some("List"));
        let moved = crate::parser::parse_program("data Seq a = Nil | Cons a (Seq a);\n0").unwrap();
        typecheck_program_typed_with_env(&moved, &mut env).unwrap();
        assert_eq!(env.show_list_owner(), None);
    }

    #[test]
    fn show_has_structural_instances_for_tuples_and_records() {
        let sources = [
            "show (1, true)",
            "show (1, \"a\", 'c')",
            "show { y: false, x: 1 }",
            "show (Cons (1, true) (Cons (2, false) Nil))",
            "show ((1, 2), { a: (Cons 1 Nil) })",
        ];
        for source in sources {
            let program = check_program(&format!("{STRING_LIST}{source}"));
            assert_eq!(program.ty, list_char(), "{source}");
        }
        for source in ["show (1, fun x -> x)", "show { f: (fun x -> x) }"] {
            let result = program_result(&format!("{STRING_LIST}{source}"));
            assert!(
                matches!(&result, Err(TypeError::NoInstance(text)) if text.starts_with("Show ")),
                "{source}: {result:?}"
            );
        }
        let ambiguous = program_result(&format!("{STRING_LIST}show (Nil, 1)"));
        assert!(
            matches!(&ambiguous, Err(TypeError::AmbiguousConstraint(text)) if text.starts_with("Show ")),
            "{ambiguous:?}"
        );
        let ord = program_result("compare (1, 2) (1, 2)").map(|typed| typed.ty);
        assert_eq!(ord, Ok(ordering_type()), "{ord:?}");
        let poly_src = format!("{STRING_LIST}let f = fun a -> fun b -> show (a, b);\n0");
        let poly = check_program(&poly_src);
        let constraints = poly
            .decls
            .iter()
            .find_map(|decl| match decl {
                TypedDecl::Let { scheme, .. } => Some(scheme.constraints.clone()),
                _ => None,
            })
            .unwrap_or_default();
        assert_eq!(constraints.len(), 2, "{constraints:?}");
        assert!(constraints.iter().all(|constraint| {
            constraint.class == "Show" && matches!(constraint.args.as_slice(), [Type::Var(_)])
        }));
    }

    #[test]
    fn eq_and_ord_have_structural_instances_for_tuples_records_and_unit() {
        for source in [
            "(1, 2) == (1, 2)",
            "{ y: 'a', x: 1 } != { x: 1, y: 'b' }",
            "() == ()",
            "(true, 1) == (false, 1)",
            "(1, 'a') < (1, 'b')",
            "((1, 2), { a: () }) >= ((1, 2), { a: () })",
            "data W a = W a deriving (Eq, Ord);\nW (1, 2) < W (1, 3)",
        ] {
            assert_eq!(check_program(source).ty, Type::Bool, "{source}");
        }
        for source in [
            "compare (1, 2) (1, 3)",
            "compare { a: 1 } { a: 2 }",
            "compare () ()",
        ] {
            assert_eq!(check_program(source).ty, ordering_type(), "{source}");
        }
        assert_eq!(
            program_result("(true, 1) < (false, 2)").map(|typed| typed.ty),
            Err(TypeError::NoInstance("Ord Bool".to_string()))
        );
        assert_eq!(
            program_result("{} == {}").map(|typed| typed.ty),
            Err(TypeError::NoInstance("Eq {}".to_string()))
        );
        let function_part = program_result("let inc = fun x -> x + 1;\n(1, inc) == (1, inc)");
        assert!(
            matches!(function_part, Err(TypeError::NoInstance(_))),
            "{function_part:?}"
        );
        let poly = check_program("let f = fun a -> fun b -> (a, b) == (a, b);\n0");
        let constraints = poly
            .decls
            .iter()
            .find_map(|decl| match decl {
                TypedDecl::Let { scheme, .. } => Some(scheme.constraints.clone()),
                _ => None,
            })
            .unwrap_or_default();
        assert_eq!(constraints.len(), 2, "{constraints:?}");
        assert!(constraints.iter().all(|constraint| {
            constraint.class == "Eq" && matches!(constraint.args.as_slice(), [Type::Var(_)])
        }));
    }

    #[test]
    fn eq_method_typechecks_on_builtin_instances() {
        for source in ["eq 1 2", "eq 'a' 'b'", "eq true false"] {
            let program = check_program(source);
            assert_eq!(program.ty, Type::Bool, "{source}");
            assert_eq!(program.method_uses, vec!["eq".to_string()], "{source}");
        }
    }

    #[test]
    fn eq_method_without_instance_is_rejected() {
        let result = program_result("let inc = fun x -> x + 1;\neq (1, inc) (1, inc)");
        assert!(
            matches!(result, Err(TypeError::NoInstance(_))),
            "{result:?}"
        );
    }

    #[test]
    fn eq_method_generalizes_with_its_constraint() {
        let program = check_program("let f = fun x -> eq x x;\n0");
        let TypedDecl::Let { scheme, .. } = &program.decls[0] else {
            panic!("expected Let decl")
        };
        assert_eq!(scheme.vars.len(), 1);
        assert_eq!(scheme.constraints.len(), 1);
        assert_eq!(scheme.constraints[0].class, "Eq");
        let param = Type::Var(scheme.vars[0].clone());
        assert_eq!(scheme.ty, Type::Fun(Box::new(param), Box::new(Type::Bool)));
    }

    #[test]
    fn user_bindings_shadow_the_eq_method() {
        for source in [
            "let eq = fun x -> x + 1;\neq 2",
            "let eq = fun x -> x + 1 in eq 2",
            "(fun eq -> eq 2) (fun x -> x + 1)",
            "let down = rec eq -> fun n -> if n == 0 then 0 else eq (n - 1) in down 3",
        ] {
            let program = check_program(source);
            assert_eq!(program.ty, Type::Int, "{source}");
            assert!(program.method_uses.is_empty(), "{source}");
        }
    }

    #[test]
    fn equality_operator_ignores_a_shadowing_eq() {
        let program = check_program("let eq = 5;\nif 1 == 2 then eq else 0");
        assert_eq!(program.ty, Type::Int);
        assert!(program.method_uses.is_empty());
    }

    #[test]
    fn method_uses_are_deduplicated() {
        let program = check_program("let a = eq 1 2;\neq true a");
        assert_eq!(program.method_uses, vec!["eq".to_string()]);
    }
}
