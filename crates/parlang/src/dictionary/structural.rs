//! The built-in structural `Eq` and `Ord` dictionaries (TM-8c2) of tuples
//! of two or more elements, non-empty records and the unit type.
//!
//! The type checker gives every tuple and non-empty record an `Eq` and an
//! `Ord` instance whose context is the same class at each part (see
//! `structural_parts`), and the unit type context-free ones. Their
//! dictionaries are typed `let`s built here, so both evaluators run the
//! same code: erasure binds them like user instance dictionaries, and Core
//! elaboration elaborates them like the structural `Show` dictionaries.
//!
//! - `$dict_Eq_<key>` takes one `Eq` dictionary per part and holds `eq`:
//!   per part `if $d0.eq l0 r0 then` the next part `else false`, and
//!   `true` after the last part.
//! - `$dict_Ord_<key>` takes one `Ord` dictionary per part and holds
//!   `$super_Eq`, the `Eq` dictionary of the same key applied to the
//!   `$super_Eq` field of each part dictionary, and a linear `compare`:
//!   per part a `match` on `$d0.compare l0 r0` whose `LT` and `GT` arms
//!   return themselves and whose `EQ` arm compares the next part, with
//!   `EQ` after the last part. Each part is compared once.
//!
//! Parts are tuple elements left to right, or record fields sorted by
//! name. A dictionary is emitted only when the program references it, and
//! an `Ord` dictionary brings its `Eq` dictionary. They go first in the
//! declarations: they reference only their own parameters, each other and
//! the `Ordering` constructors, never the string type.

use std::collections::BTreeSet;

use super::evidence::{apply_all, dictionary_type_name, superclass_field_name};
use super::show::collect_vars;
use crate::typed_ast::{
    TypedDecl, TypedExpr, TypedExprKind, TypedMatchArm, TypedPattern, TypedPatternKind,
};
use crate::types::{Type, TypeScheme, TypeVar};

/// Name of the built-in `Eq` class.
const EQ_CLASS: &str = "Eq";

/// Name of the built-in `Ord` class.
const ORD_CLASS: &str = "Ord";

/// Name of the `eq` method.
const EQ_METHOD: &str = "eq";

/// Name of the `compare` method.
const COMPARE_METHOD: &str = "compare";

/// Name prefix of every `Eq` instance dictionary.
const EQ_PREFIX: &str = "$dict_Eq_";

/// Name prefix of every `Ord` instance dictionary.
const ORD_PREFIX: &str = "$dict_Ord_";

/// Dictionary key `()` of the unit type (see `dictionary_name`).
const UNIT_KEY: &str = "()";

/// Name of the built-in `Ordering` type.
const ORDERING: &str = "Ordering";

/// The left operand `$l` of a generated method.
const LEFT: &str = "$l";

/// The right operand `$r` of a generated method.
const RIGHT: &str = "$r";

/// The shape of a built-in structural `Eq` or `Ord` dictionary.
enum Shape {
    /// The unit type: no parts, so every two values are equal.
    Unit,
    /// A tuple of this arity.
    Tuple(usize),
    /// A record with these field names, sorted.
    Record(Vec<String>),
}

impl Shape {
    /// The shape the dictionary key `key` stands for (see
    /// `dictionary_name`): `()` for the unit type, `(,)` for pairs, or
    /// `{x,y}` for records with fields `x` and `y`. `None` for any other
    /// key. The unit key is tested before the tuple keys.
    fn of_key(key: &str) -> Option<Self> {
        if key == UNIT_KEY {
            return Some(Self::Unit);
        }
        if let Some(commas) = key
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
        {
            let tuple = !commas.is_empty() && commas.chars().all(|c| c == ',');
            return tuple.then_some(Self::Tuple(commas.len() + 1));
        }
        let names = key.strip_prefix('{')?.strip_suffix('}')?;
        let record = !names.is_empty();
        record.then(|| Self::Record(names.split(',').map(str::to_string).collect()))
    }

    /// The number of parts.
    fn arity(&self) -> usize {
        match self {
            Self::Unit => 0,
            Self::Tuple(arity) => *arity,
            Self::Record(names) => names.len(),
        }
    }

    /// The head type, part `i` at the scheme variable `t<i>`.
    fn head(&self) -> Type {
        match self {
            Self::Unit => Type::Unit,
            Self::Tuple(arity) => Type::Tuple((0..*arity).map(part_var).collect()),
            Self::Record(names) => Type::Record(
                names
                    .iter()
                    .enumerate()
                    .map(|(index, name)| (name.clone(), part_var(index)))
                    .collect(),
            ),
        }
    }

    /// Each part of `subject`, in part order.
    fn parts(&self, subject: &TypedExpr) -> Vec<TypedExpr> {
        match self {
            Self::Unit => Vec::new(),
            Self::Tuple(arity) => (0..*arity)
                .map(|index| {
                    let proj = TypedExprKind::TupleProj(Box::new(subject.clone()), index);
                    node(proj, part_var(index))
                })
                .collect(),
            Self::Record(names) => names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let field = TypedExprKind::FieldAccess(Box::new(subject.clone()), name.clone());
                    node(field, part_var(index))
                })
                .collect(),
        }
    }
}

/// The scheme variable `t<index>` of part `index`.
fn part_var(index: usize) -> Type {
    Type::Var(TypeVar(index))
}

/// The dictionary parameter of part `index`: `$d0`, `$d1`, and so on.
fn dict_param(index: usize) -> String {
    format!("$d{index}")
}

/// The dictionary type `$Dict_<class> ty`.
fn dict_ty(class: &str, ty: Type) -> Type {
    Type::SumType(dictionary_type_name(class), vec![ty])
}

/// A typed node of `kind` at `ty`.
fn node(kind: TypedExprKind, ty: Type) -> TypedExpr {
    TypedExpr { kind, ty }
}

/// The monomorphic variable `name` at `ty`.
fn var(name: &str, ty: Type) -> TypedExpr {
    node(TypedExprKind::Var(name.to_string(), Vec::new()), ty)
}

/// The function type `from -> to`.
fn fun_ty(from: Type, to: Type) -> Type {
    Type::Fun(Box::new(from), Box::new(to))
}

/// `fun param -> body` with `param` at `param_ty`.
fn fun(param: &str, param_ty: Type, body: TypedExpr) -> TypedExpr {
    let ty = fun_ty(param_ty, body.ty.clone());
    node(
        TypedExprKind::Fun(param.to_string(), None, Box::new(body)),
        ty,
    )
}

/// The `Bool` literal `value`.
fn bool_lit(value: bool) -> TypedExpr {
    node(TypedExprKind::Bool(value), Type::Bool)
}

/// The built-in `Ordering` type.
fn ordering_ty() -> Type {
    Type::SumType(ORDERING.to_string(), Vec::new())
}

/// The nullary `Ordering` constructor `ctor`.
fn ordering(ctor: &str) -> TypedExpr {
    let kind = TypedExprKind::Constructor(ctor.to_string(), Vec::new());
    node(kind, ordering_ty())
}

/// A match arm on the `Ordering` constructor `ctor`.
fn ordering_arm(ctor: &str, body: TypedExpr) -> TypedMatchArm {
    TypedMatchArm {
        pattern: TypedPattern {
            kind: TypedPatternKind::Constructor(ctor.to_string(), Vec::new()),
            ty: ordering_ty(),
        },
        bindings: Vec::new(),
        body,
    }
}

/// `$d<index>.method left right`: `method` of the `class` dictionary of
/// part `index`, returning `result`, applied to the two operand parts.
fn part_call(
    class: &str,
    method: &str,
    result: Type,
    index: usize,
    left: TypedExpr,
    right: TypedExpr,
) -> TypedExpr {
    let part = part_var(index);
    let dict = var(&dict_param(index), dict_ty(class, part.clone()));
    let method_ty = fun_ty(part.clone(), fun_ty(part, result));
    let kind = TypedExprKind::FieldAccess(Box::new(dict), method.to_string());
    let select = node(kind, method_ty);
    apply_all(select, vec![left, right])
}

/// The numbered operand pairs of a generated method on `shape` at
/// `head`: part `i` of `$l` with part `i` of `$r`.
fn operand_parts(shape: &Shape, head: &Type) -> Vec<(usize, TypedExpr, TypedExpr)> {
    let lefts = shape.parts(&var(LEFT, head.clone()));
    let rights = shape.parts(&var(RIGHT, head.clone()));
    lefts
        .into_iter()
        .zip(rights)
        .enumerate()
        .map(|(index, (left, right))| (index, left, right))
        .collect()
}

/// The `eq` method of the structural dictionary for `shape` at `head`:
/// `fun $l -> fun $r ->` the parts compared left to right, `false` at the
/// first unequal part.
fn eq_method(shape: &Shape, head: &Type) -> TypedExpr {
    let parts = operand_parts(shape, head);
    let body = parts
        .into_iter()
        .rev()
        .fold(bool_lit(true), |next, (index, left, right)| {
            let same = part_call(EQ_CLASS, EQ_METHOD, Type::Bool, index, left, right);
            let otherwise = Box::new(bool_lit(false));
            let kind = TypedExprKind::If(Box::new(same), Box::new(next), otherwise);
            node(kind, Type::Bool)
        });
    fun(LEFT, head.clone(), fun(RIGHT, head.clone(), body))
}

/// The linear `compare` method of the structural dictionary for `shape`
/// at `head`: `fun $l -> fun $r ->` one `match` per part, the first
/// `LT` or `GT` decides and `EQ` moves on to the next part.
fn compare_method(shape: &Shape, head: &Type) -> TypedExpr {
    let parts = operand_parts(shape, head);
    let body = parts
        .into_iter()
        .rev()
        .fold(ordering("EQ"), |next, (index, left, right)| {
            let ord_ty = ordering_ty();
            let order = part_call(ORD_CLASS, COMPARE_METHOD, ord_ty, index, left, right);
            let arms = vec![
                ordering_arm("LT", ordering("LT")),
                ordering_arm("EQ", next),
                ordering_arm("GT", ordering("GT")),
            ];
            node(TypedExprKind::Match(Box::new(order), arms), ordering_ty())
        });
    fun(LEFT, head.clone(), fun(RIGHT, head.clone(), body))
}

/// The `let` of the structural `class` dictionary `name` for `shape`:
/// one dictionary parameter per part, at the scheme variables `t0`, `t1`,
/// and so on in part order, around the record of `fields`.
fn dictionary(
    class: &str,
    name: String,
    shape: &Shape,
    fields: Vec<(String, TypedExpr)>,
) -> TypedDecl {
    let record = node(TypedExprKind::Record(fields), dict_ty(class, shape.head()));
    let value = (0..shape.arity()).rev().fold(record, |inner, index| {
        fun(&dict_param(index), dict_ty(class, part_var(index)), inner)
    });
    TypedDecl::Let {
        name,
        ty_ann: None,
        scheme: TypeScheme {
            vars: (0..shape.arity()).map(TypeVar).collect(),
            ty: value.ty.clone(),
            constraints: Vec::new(),
        },
        value: Box::new(value),
        doc: None,
    }
}

/// The `let` of the structural `Eq` dictionary with key `key`.
fn eq_dictionary(key: &str, shape: &Shape) -> TypedDecl {
    let head = shape.head();
    let fields = vec![(EQ_METHOD.to_string(), eq_method(shape, &head))];
    dictionary(EQ_CLASS, format!("{EQ_PREFIX}{key}"), shape, fields)
}

/// The `let` of the structural `Ord` dictionary with key `key`: its
/// `$super_Eq` field is the `Eq` dictionary of the same key, applied to
/// the `$super_Eq` field of each part dictionary.
fn ord_dictionary(key: &str, shape: &Shape) -> TypedDecl {
    let head = shape.head();
    let super_field = superclass_field_name(EQ_CLASS);
    let part_eqs: Vec<TypedExpr> = (0..shape.arity())
        .map(|index| {
            let dict = var(&dict_param(index), dict_ty(ORD_CLASS, part_var(index)));
            let kind = TypedExprKind::FieldAccess(Box::new(dict), super_field.clone());
            node(kind, dict_ty(EQ_CLASS, part_var(index)))
        })
        .collect();
    let eq_head_ty = dict_ty(EQ_CLASS, head.clone());
    let eq_fn_ty = part_eqs
        .iter()
        .rev()
        .fold(eq_head_ty, |acc, part| fun_ty(part.ty.clone(), acc));
    let type_args = (0..shape.arity()).map(part_var).collect();
    let eq_name = format!("{EQ_PREFIX}{key}");
    let eq_dict = node(TypedExprKind::Var(eq_name, type_args), eq_fn_ty);
    let fields = vec![
        (super_field, apply_all(eq_dict, part_eqs)),
        (COMPARE_METHOD.to_string(), compare_method(shape, &head)),
    ];
    dictionary(ORD_CLASS, format!("{ORD_PREFIX}{key}"), shape, fields)
}

/// `decls` of a dictionary-translated program, preceded by the
/// structural `Eq` and `Ord` dictionaries that `decls` or `body`
/// reference: every `Eq` dictionary, then every `Ord` dictionary, each in
/// key order. An `Ord` dictionary also brings its `Eq` dictionary.
/// Unchanged when none is referenced.
pub(super) fn with_builtin_structural(
    decls: Vec<TypedDecl>,
    body: Option<&TypedExpr>,
) -> Vec<TypedDecl> {
    let mut used = BTreeSet::new();
    for decl in &decls {
        if let TypedDecl::Let { value, .. } = decl {
            collect_vars(value, &mut used);
        }
    }
    if let Some(body) = body {
        collect_vars(body, &mut used);
    }
    let mut eq_keys = BTreeSet::new();
    let mut ord_keys = BTreeSet::new();
    for name in &used {
        if let Some(key) = name.strip_prefix(EQ_PREFIX) {
            eq_keys.insert(key);
        }
        if let Some(key) = name.strip_prefix(ORD_PREFIX) {
            eq_keys.insert(key);
            ord_keys.insert(key);
        }
    }
    let eq_dicts = eq_keys
        .into_iter()
        .filter_map(|key| Shape::of_key(key).map(|shape| eq_dictionary(key, &shape)));
    let ord_dicts = ord_keys
        .into_iter()
        .filter_map(|key| Shape::of_key(key).map(|shape| ord_dictionary(key, &shape)));
    let mut all: Vec<TypedDecl> = eq_dicts.chain(ord_dicts).collect();
    if all.is_empty() {
        return decls;
    }
    all.extend(decls);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many `FieldAccess` nodes in `expr` select `field`.
    fn count_selections(expr: &TypedExpr, field: &str) -> usize {
        let own =
            usize::from(matches!(&expr.kind, TypedExprKind::FieldAccess(_, name) if name == field));
        let inner = match &expr.kind {
            TypedExprKind::Fun(_, _, inner)
            | TypedExprKind::FieldAccess(inner, _)
            | TypedExprKind::TupleProj(inner, _) => count_selections(inner, field),
            TypedExprKind::App(left, right) => {
                count_selections(left, field) + count_selections(right, field)
            }
            TypedExprKind::If(cond, then_branch, else_branch) => {
                count_selections(cond, field)
                    + count_selections(then_branch, field)
                    + count_selections(else_branch, field)
            }
            TypedExprKind::Match(scrutinee, arms) => {
                count_selections(scrutinee, field)
                    + arms
                        .iter()
                        .map(|arm| count_selections(&arm.body, field))
                        .sum::<usize>()
            }
            TypedExprKind::Record(fields) => fields
                .iter()
                .map(|(_, value)| count_selections(value, field))
                .sum(),
            _ => 0,
        };
        own + inner
    }

    /// The names and values of the `let`s `with_builtin_structural` adds
    /// for a body that references `name`.
    fn added(name: &str) -> Vec<(String, TypedExpr)> {
        let body = var(name, Type::Int);
        with_builtin_structural(Vec::new(), Some(&body))
            .into_iter()
            .filter_map(|decl| match decl {
                TypedDecl::Let { name, value, .. } => Some((name, *value)),
                _ => None,
            })
            .collect()
    }

    /// The names of `added(name)`.
    fn added_names(name: &str) -> Vec<String> {
        added(name).into_iter().map(|(added, _)| added).collect()
    }

    #[test]
    fn ord_brings_its_eq_dictionary_first() {
        assert_eq!(
            added_names("$dict_Ord_(,,)"),
            vec!["$dict_Eq_(,,)", "$dict_Ord_(,,)"]
        );
        assert_eq!(
            added_names("$dict_Ord_()"),
            vec!["$dict_Eq_()", "$dict_Ord_()"]
        );
        assert_eq!(added_names("$dict_Eq_{a,b}"), vec!["$dict_Eq_{a,b}"]);
    }

    #[test]
    fn other_names_add_nothing() {
        for name in [
            "$dict_Eq_Int",
            "$dict_Ord_Bool",
            "$dict_Eq_Unit",
            "$dict_Eq_{}",
            "$dict_Show_(,)",
            "x",
        ] {
            assert!(added(name).is_empty(), "{name}");
        }
    }

    #[test]
    fn each_part_is_compared_once() {
        let dicts = added("$dict_Ord_(,,)");
        let [(_, eq), (_, ord)] = dicts.as_slice() else {
            panic!("expected two dictionaries");
        };
        assert!(matches!(eq.kind, TypedExprKind::Fun(..)));
        assert_eq!(count_selections(eq, "eq"), 3);
        assert_eq!(count_selections(ord, "compare"), 3);
        assert_eq!(count_selections(ord, "$super_Eq"), 3);
    }

    #[test]
    fn unit_dictionaries_are_context_free_records() {
        let dicts = added("$dict_Ord_()");
        assert_eq!(dicts.len(), 2);
        for (name, value) in dicts {
            assert!(matches!(value.kind, TypedExprKind::Record(_)), "{name}");
        }
    }
}
