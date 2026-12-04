//! Core elaboration of dictionary-explicit programs (M2.3c), the output of
//! `crate::dictionary::insert_dictionaries`.
//!
//! - A class `C` becomes the Core data type `$Dict_C p` with one
//!   constructor `$Dict_C` whose fields are first one `$Dict_S p` per
//!   direct superclass `S` (declaration order), then the method types in
//!   class order. Method type variables other than the class parameter are
//!   bound by a `Forall` inside the field (rank-2 fields), named `m0`,
//!   `m1`, and so on, so they never shadow `p` or an elaborator type
//!   variable.
//! - A superclass projection `FieldAccess(dict, "$super_S")` is a `Case`
//!   selecting the superclass field; method positions are offset by the
//!   number of superclasses.
//! - The built-in `Eq` and `Ord` classes and the built-in `Ordering` data
//!   type are registered lazily, the first time a `$Dict_Eq`, `$Dict_Ord`
//!   or `Ordering` type is needed, so a program without dictionaries
//!   elaborates to exactly the same Core as before. Every referenced
//!   built-in dictionary `$dict_Eq_<Base>` is bound outermost to a
//!   `$Dict_Eq` constructor over the primitive `eq`, and every
//!   `$dict_Ord_<Base>` inside those to a `$Dict_Ord` constructor over the
//!   `Eq` dictionary and a `compare` built from the primitives `<` and `eq`.
//! - The built-in `Show` class arrives as an ordinary class declaration
//!   added by dictionary insertion (with the hidden `$showList` method),
//!   and its built-in dictionaries are ordinary instance dictionary
//!   `let`s. A REPL input may declare the class again; `register_class`
//!   ignores a class that is already registered.
//! - An instance dictionary `$dict_<Class>_<Tycon>` is a `TyLam` over the
//!   instance variables around a monomorphic `letrec`, so its method
//!   bodies may reference the dictionary itself. With a context the
//!   `letrec` binds the dictionary function; without one it binds a
//!   function of `Unit` that is applied to `()`. A self-reference at a
//!   different instantiation (polymorphic recursion) is unsupported.
//! - A context-free instance whose method field eagerly evaluates a
//!   self-reference (a non-lambda method body calling its own dictionary)
//!   diverges, exactly like the surface evaluator's encoding. This is not
//!   detected.
//! - A method occurrence `FieldAccess(dict, m)` is a `Case` selecting the
//!   field, then one `TyApp` per extra method variable. The instantiation
//!   is recovered by one-way matching the class signature against the
//!   occurrence type (`crate::dictionary::method_renaming`), which is total
//!   because every quantified method variable occurs in the signature. The
//!   signature's variables are first renamed apart from the matched types
//!   (`fresh_scheme`), so a shared type-variable id cannot alias them.
//!
//! Constrained functions elaborate to `TyLam`s around `$d` dictionary
//! lambdas and stay non-kernel (rule `R5`) until a Core to Core
//! specialiser exists (ADR 0010).

use parlang_core::Type as CoreType;
use parlang_core::{builder, BaseType, DataCon, DataType, Kind, Term};

use super::{unsupported, Elab, ElabError};
use crate::dictionary::{dictionary_type_name, method_renaming, superclass_field_name};
use crate::typechecker::{apply_subst, Substitution};
use crate::typed_ast::{TypedExpr, TypedExprKind};
use crate::types::{Type, TypeScheme, TypeVar};

/// Name prefix of every instance dictionary binding.
const INSTANCE_PREFIX: &str = "$dict_";

/// Name of the built-in `Eq` dictionary type and of its constructor.
const EQ_DICT: &str = "$Dict_Eq";

/// Name of the built-in `Ord` dictionary type and of its constructor.
const ORD_DICT: &str = "$Dict_Ord";

/// Name of the built-in `Ordering` data type.
pub(super) const ORDERING: &str = "Ordering";

/// Name prefix of the built-in `Ord` dictionaries.
const ORD_PREFIX: &str = "$dict_Ord_";

/// The instance dictionary whose value is being elaborated.
#[derive(Clone)]
pub(super) struct SelfDict {
    /// The dictionary binding name, for example `$dict_Eq_Nat`.
    name: String,
    /// Core type arguments of a self-reference at the same instantiation.
    vars: Vec<CoreType>,
    /// Whether the `letrec` binds a function of `Unit` (no context).
    context_free: bool,
}

/// The layout of one registered dictionary type.
#[derive(Clone)]
pub(super) struct ClassDict {
    /// Direct superclass names; their dictionaries are the leading fields.
    supers: Vec<String>,
    /// Method schemes in class order, after the superclass fields.
    methods: Vec<(String, TypeScheme)>,
}

/// Whether `name` binds an instance dictionary.
pub(super) fn is_instance_dictionary(name: &str) -> bool {
    name.starts_with(INSTANCE_PREFIX)
}

/// The base type of a built-in `Eq` dictionary name.
fn builtin_eq_base(name: &str) -> Option<BaseType> {
    match name {
        "$dict_Eq_Int" => Some(BaseType::Int),
        "$dict_Eq_Bool" => Some(BaseType::Bool),
        "$dict_Eq_Char" => Some(BaseType::Char),
        "$dict_Eq_Float" => Some(BaseType::Float),
        _ => None,
    }
}

/// The base type of a built-in `Ord` dictionary name.
fn builtin_ord_base(name: &str) -> Option<BaseType> {
    match name {
        "$dict_Ord_Int" => Some(BaseType::Int),
        "$dict_Ord_Char" => Some(BaseType::Char),
        "$dict_Ord_Float" => Some(BaseType::Float),
        _ => None,
    }
}

/// The built-in `Eq` dictionary that the built-in `Ord` dictionary `name`
/// holds as its superclass field, e.g. `$dict_Eq_Int` for `$dict_Ord_Int`.
fn ord_eq_dict_name(name: &str) -> Option<String> {
    name.strip_prefix(ORD_PREFIX)
        .map(|base| format!("$dict_Eq_{base}"))
}

/// The scheme of the built-in method `eq : a -> a -> Bool`, with the class
/// parameter first, as the type checker seeds it.
fn eq_method_scheme() -> TypeScheme {
    let param = Type::Var(TypeVar(0));
    let ty = Type::Fun(
        Box::new(param.clone()),
        Box::new(Type::Fun(Box::new(param), Box::new(Type::Bool))),
    );
    TypeScheme {
        vars: vec![TypeVar(0)],
        ty,
        constraints: Vec::new(),
    }
}

/// The scheme of the built-in method `compare : a -> a -> Ordering`, with
/// the class parameter first, as the type checker seeds it.
fn compare_method_scheme() -> TypeScheme {
    let param = Type::Var(TypeVar(0));
    let ordering = Type::SumType(ORDERING.to_string(), Vec::new());
    let ty = Type::Fun(
        Box::new(param.clone()),
        Box::new(Type::Fun(Box::new(param), Box::new(ordering))),
    );
    TypeScheme {
        vars: vec![TypeVar(0)],
        ty,
        constraints: Vec::new(),
    }
}

/// The largest type-variable id occurring in `ty`, or `None` without any.
fn max_var_id(ty: &Type) -> Option<usize> {
    match ty {
        Type::Var(TypeVar(n)) => Some(*n),
        Type::VarApp(TypeVar(n), args) => args
            .iter()
            .filter_map(max_var_id)
            .chain(std::iter::once(*n))
            .max(),
        Type::Fun(from, to) => max_var_id(from).max(max_var_id(to)),
        Type::SumType(_, items) | Type::Tuple(items) => items.iter().filter_map(max_var_id).max(),
        Type::Record(fields) => fields.values().filter_map(max_var_id).max(),
        Type::Int | Type::Bool | Type::Char | Type::Float | Type::Unit => None,
    }
}

/// `scheme` with its quantified variables renamed to ids above every id of
/// `scheme`, `head` and `actual`, so `method_renaming` never confuses a
/// signature variable with a variable of `head` or `actual`. Also returns
/// the renamed extra (non-parameter) variables in their original order.
fn fresh_scheme(scheme: &TypeScheme, head: &Type, actual: &Type) -> (TypeScheme, Vec<TypeVar>) {
    let base = [max_var_id(&scheme.ty), max_var_id(head), max_var_id(actual)]
        .into_iter()
        .flatten()
        .chain(scheme.vars.iter().map(|var| var.0))
        .max()
        .map_or(0, |max| max.saturating_add(1));
    let vars: Vec<TypeVar> = (0..scheme.vars.len())
        .map(|offset| TypeVar(base.saturating_add(offset)))
        .collect();
    let subst: Substitution = scheme
        .vars
        .iter()
        .cloned()
        .zip(vars.iter().cloned().map(Type::Var))
        .collect();
    let extras = vars.get(1..).unwrap_or_default().to_vec();
    let renamed = TypeScheme {
        vars,
        ty: apply_subst(&subst, &scheme.ty),
        constraints: Vec::new(),
    };
    (renamed, extras)
}

/// The built-in `Eq` dictionary at `base`: a `$Dict_Eq` constructor over
/// the primitive `eq`.
fn builtin_eq_dict(base: BaseType) -> Result<Term, ElabError> {
    let ty = CoreType::Base(base);
    let eq = builder::con("eq", vec![builder::var("$x")?, builder::var("$y")?])?;
    let method = builder::lam("$x", ty.clone(), builder::lam("$y", ty.clone(), eq)?)?;
    Ok(builder::con_at(EQ_DICT, vec![ty], vec![method])?)
}

/// The built-in `Ord` dictionary at `base`: a `$Dict_Ord` constructor over
/// the built-in `Eq` dictionary `eq_name` at `base` and the method
/// `fun $x $y -> if $x < $y then LT else if eq $x $y then EQ else GT`.
fn builtin_ord_dict(eq_name: &str, base: BaseType) -> Result<Term, ElabError> {
    let ty = CoreType::Base(base);
    let ordering = |ctor: &str| builder::con_at(ctor, Vec::new(), Vec::new());
    let less = builder::con("<", vec![builder::var("$x")?, builder::var("$y")?])?;
    let same = builder::con("eq", vec![builder::var("$x")?, builder::var("$y")?])?;
    let tail = builder::con("if", vec![same, ordering("EQ")?, ordering("GT")?])?;
    let body = builder::con("if", vec![less, ordering("LT")?, tail])?;
    let method = builder::lam("$x", ty.clone(), builder::lam("$y", ty.clone(), body)?)?;
    let super_eq = builder::var(eq_name)?;
    Ok(builder::con_at(ORD_DICT, vec![ty], vec![super_eq, method])?)
}

/// Name of the built-in `Eq` dictionary of `Ordering`.
const EQ_ORDERING_DICT: &str = "$dict_Eq_Ordering";

/// Name of the built-in `Ord` dictionary of `Ordering`.
const ORD_ORDERING_DICT: &str = "$dict_Ord_Ordering";

/// The constructor index of the `Ordering` variable `name`:
/// `case name of LT -> 0 | EQ -> 1 | GT -> 2`.
fn ordering_index(name: &str) -> Result<Term, ElabError> {
    let alts = vec![
        builder::alt("LT", &[], builder::int(0))?,
        builder::alt("EQ", &[], builder::int(1))?,
        builder::alt("GT", &[], builder::int(2))?,
    ];
    Ok(builder::case_(builder::var(name)?, alts))
}

/// The built-in `Eq` dictionary at `Ordering`: `eq` on the constructor
/// indexes of its operands.
fn ordering_eq_dict() -> Result<Term, ElabError> {
    let ty = CoreType::Con(ORDERING.to_string());
    let eq = builder::con("eq", vec![ordering_index("$x")?, ordering_index("$y")?])?;
    let method = builder::lam("$x", ty.clone(), builder::lam("$y", ty.clone(), eq)?)?;
    Ok(builder::con_at(EQ_DICT, vec![ty], vec![method])?)
}

/// The built-in `Ord` dictionary at `Ordering`: the `Eq` dictionary
/// `EQ_ORDERING_DICT` and a `compare` on the constructor indexes.
fn ordering_ord_dict() -> Result<Term, ElabError> {
    let ty = CoreType::Con(ORDERING.to_string());
    let result = |ctor: &str| builder::con_at(ctor, Vec::new(), Vec::new());
    let less = builder::con("<", vec![ordering_index("$x")?, ordering_index("$y")?])?;
    let same = builder::con("eq", vec![ordering_index("$x")?, ordering_index("$y")?])?;
    let tail = builder::con("if", vec![same, result("EQ")?, result("GT")?])?;
    let body = builder::con("if", vec![less, result("LT")?, tail])?;
    let method = builder::lam("$x", ty.clone(), builder::lam("$y", ty.clone(), body)?)?;
    let super_eq = builder::var(EQ_ORDERING_DICT)?;
    Ok(builder::con_at(ORD_DICT, vec![ty], vec![super_eq, method])?)
}

impl Elab {
    /// The Core name of surface type variable `n`: an override from
    /// `var_names` first, else `t<n>` when an enclosing `TyLam` binds it.
    pub(super) fn tyvar_name(&self, n: usize) -> Option<String> {
        self.var_names
            .get(&n)
            .cloned()
            .or_else(|| self.scope.contains(&n).then(|| format!("t{n}")))
    }

    /// Registers the built-in data type `name` the first time it is needed:
    /// `$Dict_Eq`, `$Dict_Ord` (after `$Dict_Eq` and `Ordering`) or
    /// `Ordering`; any other name is left alone.
    pub(super) fn ensure_dict_type(&mut self, name: &str) -> Result<(), ElabError> {
        if self.data_kinds.contains_key(name) {
            return Ok(());
        }
        match name {
            EQ_DICT => self.register_eq_dict(),
            ORD_DICT => self.register_ord_dict(),
            ORDERING => self.register_ordering(),
            _ => Ok(()),
        }
    }

    /// Registers the built-in `$Dict_Eq` data type and its class layout.
    fn register_eq_dict(&mut self) -> Result<(), ElabError> {
        let param = CoreType::Var("p".to_string());
        let field = builder::fun_ty(
            param.clone(),
            builder::fun_ty(param, CoreType::Base(BaseType::Bool)),
        );
        self.register_data(DataType {
            name: EQ_DICT.to_string(),
            params: vec!["p".to_string()],
            param_kinds: vec![Kind::Star],
            ctors: vec![DataCon {
                name: EQ_DICT.to_string(),
                fields: vec![field],
            }],
        })?;
        self.classes.insert(
            EQ_DICT.to_string(),
            ClassDict {
                supers: Vec::new(),
                methods: vec![("eq".to_string(), eq_method_scheme())],
            },
        );
        Ok(())
    }

    /// Registers the built-in `$Dict_Ord` data type and its class layout: a
    /// `$Dict_Eq p` superclass field, then `compare : p -> p -> Ordering`.
    fn register_ord_dict(&mut self) -> Result<(), ElabError> {
        self.ensure_dict_type(EQ_DICT)?;
        self.ensure_dict_type(ORDERING)?;
        let param = CoreType::Var("p".to_string());
        let super_eq = CoreType::App(
            Box::new(CoreType::Con(EQ_DICT.to_string())),
            Box::new(param.clone()),
        );
        let compare = builder::fun_ty(
            param.clone(),
            builder::fun_ty(param, CoreType::Con(ORDERING.to_string())),
        );
        self.register_data(DataType {
            name: ORD_DICT.to_string(),
            params: vec!["p".to_string()],
            param_kinds: vec![Kind::Star],
            ctors: vec![DataCon {
                name: ORD_DICT.to_string(),
                fields: vec![super_eq, compare],
            }],
        })?;
        self.classes.insert(
            ORD_DICT.to_string(),
            ClassDict {
                supers: vec!["Eq".to_string()],
                methods: vec![("compare".to_string(), compare_method_scheme())],
            },
        );
        Ok(())
    }

    /// Registers the built-in `Ordering` data type with the nullary
    /// constructors `LT`, `EQ` and `GT`.
    fn register_ordering(&mut self) -> Result<(), ElabError> {
        let ctors = ["LT", "EQ", "GT"]
            .into_iter()
            .map(|ctor| DataCon {
                name: ctor.to_string(),
                fields: Vec::new(),
            })
            .collect();
        self.register_data(DataType {
            name: ORDERING.to_string(),
            params: Vec::new(),
            param_kinds: Vec::new(),
            ctors,
        })
    }

    /// Registers the dictionary data type `$Dict_<class>` of a user class:
    /// parameter `p` of kind `param_kind`, one `$Dict_S p` field per
    /// superclass `S`, then one field per method in order.
    pub(super) fn register_class(
        &mut self,
        class: &str,
        param_kind: &Kind,
        superclasses: &[String],
        methods: &[(String, TypeScheme)],
    ) -> Result<(), ElabError> {
        let dict_type = dictionary_type_name(class);
        // A REPL input declares the built-in `Show` class again whenever it
        // uses it; the type checker rejects every other repeated class.
        if self.classes.contains_key(&dict_type) {
            return Ok(());
        }
        let mut fields = Vec::with_capacity(superclasses.len() + methods.len());
        for superclass in superclasses {
            let super_type = dictionary_type_name(superclass);
            self.ensure_dict_type(&super_type)?;
            fields.push(CoreType::App(
                Box::new(CoreType::Con(super_type)),
                Box::new(CoreType::Var("p".to_string())),
            ));
        }
        for (_, scheme) in methods {
            fields.push(self.method_field_type(scheme)?);
        }
        self.register_data(DataType {
            name: dict_type.clone(),
            params: vec!["p".to_string()],
            param_kinds: vec![param_kind.clone()],
            ctors: vec![DataCon {
                name: dict_type.clone(),
                fields,
            }],
        })?;
        self.classes.insert(
            dict_type,
            ClassDict {
                supers: superclasses.to_vec(),
                methods: methods.to_vec(),
            },
        );
        Ok(())
    }

    /// The Core field type of one method: its signature with the class
    /// parameter named `p` and each extra variable bound by a `Forall`
    /// named `m<i>`, the first extra variable outermost.
    fn method_field_type(&mut self, scheme: &TypeScheme) -> Result<CoreType, ElabError> {
        let Some((param, extras)) = scheme.vars.split_first() else {
            return Err(unsupported(
                "class method",
                "method scheme without a class parameter",
            ));
        };
        let kinds = crate::kind_check::infer_type_var_kinds(&self.data_kinds, &scheme.ty);
        let binders: Vec<String> = (0..extras.len()).map(|i| format!("m{i}")).collect();
        let saved = self.var_names.clone();
        self.var_names.insert(param.0, "p".to_string());
        for (extra, binder) in extras.iter().zip(&binders) {
            self.var_names.insert(extra.0, binder.clone());
        }
        let converted = self.conv_type(&scheme.ty);
        self.var_names = saved;
        let mut ty = converted?;
        for (extra, binder) in extras.iter().zip(&binders).rev() {
            let kind = kinds.get(extra).cloned().unwrap_or(Kind::Star);
            ty = builder::forall_k(binder, kind, ty)?;
        }
        Ok(ty)
    }

    /// Elaborates a variable naming a dictionary: a self-reference of the
    /// instance dictionary being elaborated, or a built-in `Eq` dictionary,
    /// which is recorded so `wrap_builtin_dicts` binds it. `None` for every
    /// other name.
    pub(super) fn elab_dict_var(
        &mut self,
        name: &str,
        type_args: &[Type],
    ) -> Result<Option<Term>, ElabError> {
        if let Some(current) = self
            .self_dict
            .clone()
            .filter(|current| current.name == name)
        {
            let mut args = Vec::with_capacity(type_args.len());
            for ty in type_args {
                args.push(self.conv_type(ty)?);
            }
            if args != current.vars {
                return Err(unsupported(
                    "instance dictionary",
                    &format!("{name} is used at another instantiation (polymorphic recursion)"),
                ));
            }
            let reference = builder::var(name)?;
            if current.context_free {
                return Ok(Some(builder::app(reference, builder::unit())));
            }
            return Ok(Some(reference));
        }
        let ordering_eq = name == EQ_ORDERING_DICT;
        if builtin_eq_base(name).is_some() || ordering_eq {
            self.ensure_dict_type(EQ_DICT)?;
            if ordering_eq {
                self.ensure_dict_type(ORDERING)?;
            }
            self.builtin_dicts.insert(name.to_string());
        }
        let ordering_ord = name == ORD_ORDERING_DICT;
        if let Some(eq_name) =
            ord_eq_dict_name(name).filter(|_| builtin_ord_base(name).is_some() || ordering_ord)
        {
            self.ensure_dict_type(ORD_DICT)?;
            self.builtin_dicts.insert(eq_name);
            self.builtin_dicts.insert(name.to_string());
        }
        Ok(None)
    }

    /// Binds every referenced built-in dictionary around `body`: each
    /// `$dict_Eq_<Base>` outside each `$dict_Ord_<Base>`, which uses it
    /// (the `BTreeSet` name order puts `Eq` before `Ord`).
    pub(super) fn wrap_builtin_dicts(&mut self, body: Term) -> Result<Term, ElabError> {
        let mut acc = body;
        for name in std::mem::take(&mut self.builtin_dicts).into_iter().rev() {
            let dict = if let Some(base) = builtin_eq_base(&name) {
                builtin_eq_dict(base)?
            } else if let Some(base) = builtin_ord_base(&name) {
                let Some(eq_name) = ord_eq_dict_name(&name) else {
                    continue;
                };
                builtin_ord_dict(&eq_name, base)?
            } else if name == EQ_ORDERING_DICT {
                ordering_eq_dict()?
            } else if name == ORD_ORDERING_DICT {
                ordering_ord_dict()?
            } else {
                continue;
            };
            acc = builder::let_(&name, dict, acc)?;
        }
        Ok(acc)
    }

    /// Elaborates the instance dictionary binding `name`: `scheme` holds the
    /// instance variables over the dictionary type, and `value` is a record,
    /// or a function of the context dictionaries returning one.
    pub(super) fn elab_instance_dict(
        &mut self,
        name: &str,
        scheme: &TypeScheme,
        value: &TypedExpr,
    ) -> Result<Term, ElabError> {
        let depth = self.scope.len();
        self.scope.extend(scheme.vars.iter().map(|var| var.0));
        let result = self.instance_letrec(name, scheme, value);
        self.scope.truncate(depth);
        self.self_dict = None;
        let mut term = result?;
        let kinds = crate::kind_check::infer_type_var_kinds(&self.data_kinds, &scheme.ty);
        for var in scheme.vars.iter().rev() {
            let kind = kinds.get(var).cloned().unwrap_or(Kind::Star);
            term = builder::tylam_k(&format!("t{}", var.0), kind, term)?;
        }
        Ok(term)
    }

    /// The monomorphic `letrec` binding the instance dictionary `name`, so
    /// method bodies can reference it (see the module documentation).
    fn instance_letrec(
        &mut self,
        name: &str,
        scheme: &TypeScheme,
        value: &TypedExpr,
    ) -> Result<Term, ElabError> {
        let dict_ty = self.conv_type(&scheme.ty)?;
        let context_free = !matches!(value.kind, TypedExprKind::Fun(..));
        self.self_dict = Some(SelfDict {
            name: name.to_string(),
            vars: scheme
                .vars
                .iter()
                .map(|var| CoreType::Var(format!("t{}", var.0)))
                .collect(),
            context_free,
        });
        let body = self.elab_expr(value)?;
        if !context_free {
            return Ok(builder::letrec(name, dict_ty, body, builder::var(name)?)?);
        }
        let unit_ty = CoreType::Base(BaseType::Unit);
        let param = self.fresh_name("u");
        let thunk = builder::lam(&param, unit_ty.clone(), body)?;
        let ann = builder::fun_ty(unit_ty, dict_ty);
        let applied = builder::app(builder::var(name)?, builder::unit());
        Ok(builder::letrec(name, ann, thunk, applied)?)
    }

    /// Elaborates a dictionary record of type `dict_type args` into the
    /// dictionary constructor, one method field per class method in order.
    pub(super) fn elab_dict_record(
        &mut self,
        dict_type: &str,
        args: &[Type],
        fields: &[(String, TypedExpr)],
    ) -> Result<Term, ElabError> {
        self.ensure_dict_type(dict_type)?;
        let [head] = args else {
            return Err(unsupported(
                "dictionary",
                "dictionary type without exactly one argument",
            ));
        };
        let Some(info) = self.classes.get(dict_type).cloned() else {
            return Err(unsupported(
                "dictionary",
                &format!("unknown dictionary type {dict_type}"),
            ));
        };
        if info.supers.len() + info.methods.len() != fields.len() {
            return Err(unsupported(
                "dictionary",
                "dictionary fields do not match the class superclasses and methods",
            ));
        }
        let order_error = || unsupported("dictionary", "dictionary fields are not in class order");
        let head_ty = self.conv_type(head)?;
        let split = info.supers.len();
        let super_fields = fields.get(..split).unwrap_or_default();
        let method_fields = fields.get(split..).unwrap_or_default();
        let mut values = Vec::with_capacity(fields.len());
        for (superclass, (field, value)) in info.supers.iter().zip(super_fields) {
            let expected = superclass_field_name(superclass);
            if *field != expected {
                return Err(order_error());
            }
            values.push(self.elab_expr(value)?);
        }
        for ((method, scheme), (field, value)) in info.methods.iter().zip(method_fields) {
            if method != field {
                return Err(order_error());
            }
            values.push(self.elab_method_body(scheme, head, value)?);
        }
        Ok(builder::con_at(dict_type, vec![head_ty], values)?)
    }

    /// Elaborates one instance method `body` against its class `scheme` at
    /// `head`. Head-variable images take the Core names of the instance
    /// variables, and each extra variable's image becomes a fresh `TyLam`
    /// binder, in the field's `Forall` order.
    fn elab_method_body(
        &mut self,
        scheme: &TypeScheme,
        head: &Type,
        body: &TypedExpr,
    ) -> Result<Term, ElabError> {
        let mismatch = || {
            unsupported(
                "instance method",
                "method body does not match its class signature",
            )
        };
        let (renamed, fresh_extras) = fresh_scheme(scheme, head, &body.ty);
        let renaming = method_renaming(&renamed, head, &body.ty).ok_or_else(mismatch)?;
        let mut overrides = Vec::new();
        for (var, image) in &renaming {
            if fresh_extras.contains(var) {
                continue;
            }
            if let (Type::Var(image_var), Some(core_name)) = (image, self.tyvar_name(var.0)) {
                overrides.push((image_var.0, core_name));
            }
        }
        let kinds = crate::kind_check::infer_type_var_kinds(&self.data_kinds, &scheme.ty);
        let extras = scheme.vars.get(1..).unwrap_or_default();
        let mut binders = Vec::with_capacity(extras.len());
        for (extra, fresh_extra) in extras.iter().zip(&fresh_extras) {
            let Some(Type::Var(image_var)) = renaming.get(fresh_extra) else {
                return Err(mismatch());
            };
            let binder = self.fresh_name("m");
            overrides.push((image_var.0, binder.clone()));
            binders.push((binder, kinds.get(extra).cloned().unwrap_or(Kind::Star)));
        }
        let saved = self.var_names.clone();
        self.var_names.extend(overrides);
        let result = self.elab_expr(body);
        self.var_names = saved;
        let mut term = result?;
        for (binder, kind) in binders.into_iter().rev() {
            term = builder::tylam_k(&binder, kind, term)?;
        }
        Ok(term)
    }

    /// Elaborates `inner.field` at occurrence type `ty`: a method selection
    /// when `inner` is a dictionary, else a record field access.
    pub(super) fn elab_projection(
        &mut self,
        ty: &Type,
        inner: &TypedExpr,
        field: &str,
    ) -> Result<Term, ElabError> {
        if let Type::SumType(dict_type, args) = &inner.ty {
            if let Some(position) = self.superclass_position(dict_type, field) {
                return self.elab_super_select(dict_type, inner, position);
            }
            return self.elab_method_select(ty, dict_type, args, inner, field);
        }
        self.elab_field_access(inner, field)
    }

    /// The field position of the `$super_` field `field` in the
    /// registered dictionary type `dict_type`, if it is one.
    fn superclass_position(&self, dict_type: &str, field: &str) -> Option<usize> {
        self.classes
            .get(dict_type)?
            .supers
            .iter()
            .position(|superclass| superclass_field_name(superclass) == field)
    }

    /// Selects the superclass dictionary at field `position` of dictionary
    /// `inner` of type `dict_type`: a `Case` binding every field. No type
    /// application follows; the result is `$Dict_S` at the same argument.
    fn elab_super_select(
        &mut self,
        dict_type: &str,
        inner: &TypedExpr,
        position: usize,
    ) -> Result<Term, ElabError> {
        let count = self
            .classes
            .get(dict_type)
            .map_or(0, |info| info.supers.len() + info.methods.len());
        let scrut = self.elab_expr(inner)?;
        let binders: Vec<String> = (0..count).map(|_| self.fresh_name("f")).collect();
        let refs: Vec<&str> = binders.iter().map(String::as_str).collect();
        let Some(selected) = binders.get(position).map(String::as_str) else {
            return Err(unsupported(
                "superclass selection",
                "superclass position out of range",
            ));
        };
        Ok(builder::case_(
            scrut,
            vec![builder::alt(dict_type, &refs, builder::var(selected)?)?],
        ))
    }

    /// Selects method `field` from dictionary `inner` of type
    /// `dict_type args`, then applies the method's extra type variables as
    /// instantiated by the occurrence type `ty`.
    fn elab_method_select(
        &mut self,
        ty: &Type,
        dict_type: &str,
        args: &[Type],
        inner: &TypedExpr,
        field: &str,
    ) -> Result<Term, ElabError> {
        self.ensure_dict_type(dict_type)?;
        let selection_error = |reason: &str| unsupported("method selection", reason);
        let [head] = args else {
            return Err(selection_error(
                "dictionary type without exactly one argument",
            ));
        };
        let Some(info) = self.classes.get(dict_type) else {
            return Err(selection_error(&format!(
                "unknown dictionary type {dict_type}"
            )));
        };
        let offset = info.supers.len();
        let count = offset + info.methods.len();
        let Some((position, scheme)) = info
            .methods
            .iter()
            .enumerate()
            .find(|(_, (method, _))| method == field)
            .map(|(index, (_, scheme))| (offset + index, scheme.clone()))
        else {
            return Err(selection_error(&format!(
                "no method {field} in {dict_type}"
            )));
        };
        let (renamed, fresh_extras) = fresh_scheme(&scheme, head, ty);
        let Some(renaming) = method_renaming(&renamed, head, ty) else {
            return Err(selection_error(
                "occurrence type does not match the class signature",
            ));
        };
        let scrut = self.elab_expr(inner)?;
        let binders: Vec<String> = (0..count).map(|_| self.fresh_name("f")).collect();
        let refs: Vec<&str> = binders.iter().map(String::as_str).collect();
        let Some(selected) = binders.get(position).map(String::as_str) else {
            return Err(selection_error("method position out of range"));
        };
        let mut term = builder::case_(
            scrut,
            vec![builder::alt(dict_type, &refs, builder::var(selected)?)?],
        );
        for fresh_extra in &fresh_extras {
            let Some(instance) = renaming.get(fresh_extra) else {
                return Err(selection_error("extra method variable not instantiated"));
            };
            term = builder::tyapp(term, self.conv_type(instance)?);
        }
        Ok(term)
    }
}
