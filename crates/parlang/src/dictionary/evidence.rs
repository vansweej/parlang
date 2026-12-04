//! Evidence for class constraints: which dictionary satisfies `C t`, and
//! the typed expression that builds that dictionary.

use std::fmt;

use crate::typechecker::{structural_parts, TypeEnv};
use crate::typed_ast::{TypedExpr, TypedExprKind};
use crate::types::{Constraint, Type};

/// Why dictionary insertion failed. Every case breaks an invariant of a
/// program that type-checked; it is reported instead of panicking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictError {
    /// No dictionary parameter in scope and no instance satisfies the
    /// rendered constraint.
    NoEvidence(String),
    /// The class of a constraint is not declared.
    UnknownClass(String),
    /// An instance head that is neither a base type nor a data type.
    UnsupportedInstanceHead(String),
    /// An instance method that is missing, extra, or whose type is not a
    /// renaming of its class signature.
    MethodShape {
        /// Dictionary name of the instance.
        instance: String,
        /// Name of the method.
        method: String,
    },
}

impl fmt::Display for DictError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DictError::NoEvidence(constraint) => {
                write!(f, "no dictionary for constraint {constraint}")
            }
            DictError::UnknownClass(class) => write!(f, "unknown class {class}"),
            DictError::UnsupportedInstanceHead(head) => {
                write!(f, "unsupported instance head {head}")
            }
            DictError::MethodShape { instance, method } => write!(
                f,
                "method {method} of {instance} does not match its class signature"
            ),
        }
    }
}

impl std::error::Error for DictError {}

/// How one class constraint is satisfied.
#[derive(Debug, Clone, PartialEq)]
pub enum Evidence {
    /// The dictionary parameter `name` of an enclosing constrained binding,
    /// instance or trailing body.
    Param {
        /// Dictionary parameter name, e.g. `$d0`.
        name: String,
        /// The constraint the parameter stands for.
        constraint: Constraint,
    },
    /// The instance dictionary `name` at the head arguments `args`, applied
    /// to the evidence for its context in context order.
    Instance {
        /// Instance dictionary name, e.g. `$dict_Eq_Int`.
        name: String,
        /// The constraint this instance satisfies.
        constraint: Constraint,
        /// Type arguments of the instance head (empty for a base type).
        args: Vec<Type>,
        /// Evidence for each context constraint of the instance.
        context: Vec<Evidence>,
    },
    /// The superclass dictionary for `constraint`, projected out of the
    /// dictionary `from` denotes through its `$super_<class>` field.
    Super {
        /// Evidence for the subclass dictionary.
        from: Box<Evidence>,
        /// The superclass constraint this projection satisfies.
        constraint: Constraint,
    },
}

/// The dictionary field holding the `class` superclass dictionary:
/// `$super_<class>`. The `$` prefix cannot clash with a method name.
pub fn superclass_field_name(class: &str) -> String {
    format!("$super_{class}")
}

/// The nominal dictionary type constructor of `class`: `$Dict_<class>`.
/// The `$` prefix cannot clash with a user type name.
pub fn dictionary_type_name(class: &str) -> String {
    format!("$Dict_{class}")
}

/// The deterministic dictionary name of the `class` instance with `head`:
/// `$dict_<class>_<tycon>`. The `$` prefix cannot clash with user names.
///
/// # Errors
///
/// `UnsupportedInstanceHead` when `head` is not a base type, a data type,
/// a tuple or a non-empty record. A tuple is keyed `(,)` (one comma fewer
/// than its arity) and a record `{x,y}` (its sorted field names), like the
/// synthetic Core types of tuples and records. The unit type is keyed
/// `()`, which no data type can be named, so a user type `Unit` keeps its
/// own dictionaries.
pub fn dictionary_name(class: &str, head: &Type) -> Result<String, DictError> {
    let key = match head {
        Type::Int => "Int".to_string(),
        Type::Bool => "Bool".to_string(),
        Type::Char => "Char".to_string(),
        Type::Float => "Float".to_string(),
        Type::Unit => "()".to_string(),
        Type::SumType(name, _) => name.clone(),
        Type::Tuple(items) if items.len() >= 2 => format!("({})", ",".repeat(items.len() - 1)),
        Type::Record(fields) if !fields.is_empty() => {
            let mut names: Vec<&str> = fields.keys().map(String::as_str).collect();
            names.sort_unstable();
            format!("{{{}}}", names.join(","))
        }
        other => return Err(DictError::UnsupportedInstanceHead(other.to_string())),
    };
    Ok(format!("$dict_{class}_{key}"))
}

/// The nominal type of the dictionary for `constraint`:
/// `$Dict_<class> arg`.
///
/// # Errors
///
/// `UnknownClass` for an undeclared class; `NoEvidence` when the
/// constraint does not have exactly one argument.
pub fn dictionary_type(env: &TypeEnv, constraint: &Constraint) -> Result<Type, DictError> {
    if env.class_info(&constraint.class).is_none() {
        return Err(DictError::UnknownClass(constraint.class.clone()));
    }
    let [arg] = constraint.args.as_slice() else {
        return Err(DictError::NoEvidence(constraint.to_string()));
    };
    Ok(Type::SumType(
        dictionary_type_name(&constraint.class),
        vec![arg.clone()],
    ))
}

/// Evidence for `constraint`: an equal given first (innermost wins), then
/// a projection out of a given whose class has the wanted class as a
/// transitive superclass at the same arguments, else the matching
/// instance with evidence for its context, solved in turn.
/// Recursion terminates because a Haskell 98 instance context only
/// constrains variables of the instance head.
///
/// # Errors
///
/// `NoEvidence` when neither a given nor an instance applies;
/// `UnsupportedInstanceHead` from `dictionary_name`.
pub fn solve(
    env: &TypeEnv,
    givens: &[(Constraint, String)],
    constraint: &Constraint,
) -> Result<Evidence, DictError> {
    if let Some((_, name)) = givens.iter().rev().find(|(given, _)| given == constraint) {
        return Ok(Evidence::Param {
            name: name.clone(),
            constraint: constraint.clone(),
        });
    }
    if let Some(evidence) = superclass_evidence(env, givens, constraint) {
        return Ok(evidence);
    }
    let Some((head, context)) = env.matching_instance(constraint) else {
        return Err(DictError::NoEvidence(constraint.to_string()));
    };
    let name = dictionary_name(&constraint.class, &head)?;
    let args = match constraint.args.as_slice() {
        [Type::SumType(_, args)] => args.clone(),
        [other] => structural_parts(other).unwrap_or_default(),
        _ => Vec::new(),
    };
    let context = context
        .iter()
        .map(|wanted| solve(env, givens, wanted))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Evidence::Instance {
        name,
        constraint: constraint.clone(),
        args,
        context,
    })
}

/// Evidence projecting `constraint` out of the innermost given whose class
/// has the class of `constraint` as a transitive superclass at the same
/// arguments: the given parameter, then one `Super` step per class on the
/// `TypeEnv::superclass_path`. Projection requires identical arguments,
/// which always holds for givens today (instance contexts and generalised
/// schemes constrain type variables); otherwise `solve` falls back to
/// instances.
fn superclass_evidence(
    env: &TypeEnv,
    givens: &[(Constraint, String)],
    constraint: &Constraint,
) -> Option<Evidence> {
    givens.iter().rev().find_map(|(given, name)| {
        if given.args != constraint.args {
            return None;
        }
        let path = env.superclass_path(&given.class, &constraint.class)?;
        let start = Evidence::Param {
            name: name.clone(),
            constraint: given.clone(),
        };
        Some(
            path.into_iter()
                .fold(start, |inner, class| Evidence::Super {
                    from: Box::new(inner),
                    constraint: Constraint {
                        class,
                        args: given.args.clone(),
                    },
                }),
        )
    })
}

/// The typed expression building the dictionary `evidence` denotes: the
/// parameter itself, or the instance dictionary applied to its context
/// dictionaries.
///
/// # Errors
///
/// Any `dictionary_type` error.
pub fn evidence_expr(env: &TypeEnv, evidence: &Evidence) -> Result<TypedExpr, DictError> {
    match evidence {
        Evidence::Param { name, constraint } => Ok(TypedExpr {
            kind: TypedExprKind::Var(name.clone(), Vec::new()),
            ty: dictionary_type(env, constraint)?,
        }),
        Evidence::Instance {
            name,
            constraint,
            args,
            context,
        } => {
            let dict_ty = dictionary_type(env, constraint)?;
            let parts = context
                .iter()
                .map(|inner| evidence_expr(env, inner))
                .collect::<Result<Vec<_>, _>>()?;
            let fun_ty = parts.iter().rev().fold(dict_ty, |acc, part| {
                Type::Fun(Box::new(part.ty.clone()), Box::new(acc))
            });
            let head = TypedExpr {
                kind: TypedExprKind::Var(name.clone(), args.clone()),
                ty: fun_ty,
            };
            Ok(apply_all(head, parts))
        }
        Evidence::Super { from, constraint } => {
            let inner = evidence_expr(env, from)?;
            Ok(TypedExpr {
                kind: TypedExprKind::FieldAccess(
                    Box::new(inner),
                    superclass_field_name(&constraint.class),
                ),
                ty: dictionary_type(env, constraint)?,
            })
        }
    }
}

/// Apply `func` to each of `args` in order. Each `App` node is typed with
/// the codomain of its function type.
pub fn apply_all(func: TypedExpr, args: Vec<TypedExpr>) -> TypedExpr {
    args.into_iter().fold(func, |acc, arg| {
        let ty = match &acc.ty {
            Type::Fun(_, result) => (**result).clone(),
            other => other.clone(),
        };
        TypedExpr {
            kind: TypedExprKind::App(Box::new(acc), Box::new(arg)),
            ty,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_program;
    use crate::typechecker::typecheck_program_typed_with_env;
    use crate::types::TypeVar;

    const BOX: &str = "data Box a = MkBox a;\ninstance Eq a => Eq (Box a) where { eq = fun x -> fun y -> true };\n0";

    fn env_for(source: &str) -> TypeEnv {
        let program = parse_program(source).unwrap();
        let mut env = TypeEnv::new();
        typecheck_program_typed_with_env(&program, &mut env).unwrap();
        env
    }

    fn eq_on(ty: Type) -> Constraint {
        Constraint {
            class: "Eq".to_string(),
            args: vec![ty],
        }
    }

    fn boxed_int() -> Type {
        Type::SumType("Box".to_string(), vec![Type::Int])
    }

    #[test]
    fn builtin_eq_int_is_an_instance_dictionary() {
        let env = TypeEnv::new();
        let evidence = solve(&env, &[], &eq_on(Type::Int)).unwrap();
        assert_eq!(
            evidence,
            Evidence::Instance {
                name: "$dict_Eq_Int".to_string(),
                constraint: eq_on(Type::Int),
                args: Vec::new(),
                context: Vec::new(),
            }
        );
    }

    #[test]
    fn a_matching_given_wins() {
        let env = TypeEnv::new();
        let wanted = eq_on(Type::Var(TypeVar(7)));
        let givens = vec![(wanted.clone(), "$d0".to_string())];
        assert_eq!(
            solve(&env, &givens, &wanted).unwrap(),
            Evidence::Param {
                name: "$d0".to_string(),
                constraint: wanted,
            }
        );
    }

    #[test]
    fn instance_context_is_solved_recursively() {
        let env = env_for(BOX);
        let Evidence::Instance {
            name,
            args,
            context,
            ..
        } = solve(&env, &[], &eq_on(boxed_int())).unwrap()
        else {
            panic!("expected an instance");
        };
        assert_eq!(name, "$dict_Eq_Box");
        assert_eq!(args, vec![Type::Int]);
        assert_eq!(context.len(), 1);
    }

    #[test]
    fn unsolvable_constraints_are_errors() {
        let env = TypeEnv::new();
        let free = eq_on(Type::Var(TypeVar(3)));
        assert!(matches!(
            solve(&env, &[], &free),
            Err(DictError::NoEvidence(_))
        ));
        let function = Type::Fun(Box::new(Type::Int), Box::new(Type::Int));
        assert!(matches!(
            solve(&env, &[], &eq_on(function)),
            Err(DictError::NoEvidence(_))
        ));
    }

    #[test]
    fn dictionary_type_is_nominal() {
        let env = TypeEnv::new();
        assert_eq!(
            dictionary_type(&env, &eq_on(Type::Int)).unwrap(),
            Type::SumType("$Dict_Eq".to_string(), vec![Type::Int])
        );
        let unknown = Constraint {
            class: "Nope".to_string(),
            args: vec![Type::Int],
        };
        assert!(matches!(
            dictionary_type(&env, &unknown),
            Err(DictError::UnknownClass(_))
        ));
    }

    #[test]
    fn evidence_expr_applies_the_instance_to_its_context() {
        let env = env_for(BOX);
        let evidence = solve(&env, &[], &eq_on(boxed_int())).unwrap();
        let built = evidence_expr(&env, &evidence).unwrap();
        assert!(matches!(built.kind, TypedExprKind::App(_, _)));
        assert_eq!(
            built.ty,
            Type::SumType("$Dict_Eq".to_string(), vec![boxed_int()])
        );
    }

    const ORD_TOP: &str = "class Eq a => Leq a where { lte : a -> a -> Bool };\nclass Leq a => Top a where { top : a -> Int };\n0";

    fn on(class: &str, ty: Type) -> Constraint {
        Constraint {
            class: class.to_string(),
            args: vec![ty],
        }
    }

    #[test]
    fn a_subclass_given_projects_its_superclass() {
        let env = env_for(ORD_TOP);
        let var = Type::Var(TypeVar(7));
        let givens = vec![(on("Leq", var.clone()), "$d0".to_string())];
        assert_eq!(
            solve(&env, &givens, &eq_on(var.clone())).unwrap(),
            Evidence::Super {
                from: Box::new(Evidence::Param {
                    name: "$d0".to_string(),
                    constraint: on("Leq", var.clone()),
                }),
                constraint: eq_on(var),
            }
        );
    }

    #[test]
    fn superclass_projection_follows_a_chain() {
        let env = env_for(ORD_TOP);
        let var = Type::Var(TypeVar(7));
        let givens = vec![(on("Top", var.clone()), "$d0".to_string())];
        let evidence = solve(&env, &givens, &eq_on(var.clone())).unwrap();
        let Evidence::Super { from, constraint } = &evidence else {
            panic!("expected a projection");
        };
        assert_eq!(constraint, &eq_on(var.clone()));
        assert!(
            matches!(from.as_ref(), Evidence::Super { constraint, .. } if constraint.class == "Leq")
        );
        let built = evidence_expr(&env, &evidence).unwrap();
        let TypedExprKind::FieldAccess(inner, field) = &built.kind else {
            panic!("expected a field access");
        };
        assert_eq!(field, "$super_Eq");
        assert!(matches!(&inner.kind, TypedExprKind::FieldAccess(_, name) if name == "$super_Leq"));
        assert_eq!(built.ty, Type::SumType("$Dict_Eq".to_string(), vec![var]));
    }

    #[test]
    fn unit_heads_name_the_builtin_show_dictionary() {
        assert_eq!(
            dictionary_name("Show", &Type::Unit),
            Ok("$dict_Show_()".to_string())
        );
        let user_unit = Type::SumType("Unit".to_string(), Vec::new());
        assert_eq!(
            dictionary_name("Show", &user_unit),
            Ok("$dict_Show_Unit".to_string())
        );
        let env = TypeEnv::new();
        let evidence = solve(&env, &[], &on("Show", Type::Unit)).unwrap();
        assert!(
            matches!(&evidence, Evidence::Instance { name, .. } if name == "$dict_Show_()"),
            "{evidence:?}"
        );
    }

    #[test]
    fn structural_show_heads_name_tuple_and_record_dictionaries() {
        let pair = Type::Tuple(vec![Type::Int, Type::Bool]);
        assert_eq!(
            dictionary_name("Show", &pair),
            Ok("$dict_Show_(,)".to_string())
        );
        let triple = Type::Tuple(vec![Type::Int; 3]);
        assert_eq!(
            dictionary_name("Show", &triple),
            Ok("$dict_Show_(,,)".to_string())
        );
        let record = Type::Record(std::collections::HashMap::from([
            ("y".to_string(), Type::Bool),
            ("x".to_string(), Type::Int),
        ]));
        assert_eq!(
            dictionary_name("Show", &record),
            Ok("$dict_Show_{x,y}".to_string())
        );
        let empty = Type::Record(std::collections::HashMap::new());
        assert!(matches!(
            dictionary_name("Show", &empty),
            Err(DictError::UnsupportedInstanceHead(_))
        ));
        let env = TypeEnv::new();
        let Evidence::Instance {
            name,
            args,
            context,
            ..
        } = solve(&env, &[], &on("Show", record)).unwrap()
        else {
            panic!("expected an instance");
        };
        assert_eq!(name, "$dict_Show_{x,y}");
        assert_eq!(args, vec![Type::Int, Type::Bool]);
        assert!(matches!(
            context.as_slice(),
            [Evidence::Instance { name, .. }, _] if name == "$dict_Show_Int"
        ));
        assert!(matches!(
            solve(&env, &[], &eq_on(empty)),
            Err(DictError::NoEvidence(_))
        ));
    }

    #[test]
    fn structural_eq_and_ord_heads_solve_through_their_parts() {
        let env = TypeEnv::new();
        let pair = Type::Tuple(vec![Type::Int, Type::Char]);
        let Evidence::Instance {
            name,
            args,
            context,
            ..
        } = solve(&env, &[], &eq_on(pair.clone())).unwrap()
        else {
            panic!("expected an instance");
        };
        assert_eq!(name, "$dict_Eq_(,)");
        assert_eq!(args, vec![Type::Int, Type::Char]);
        assert!(matches!(
            context.as_slice(),
            [Evidence::Instance { name, .. }, _] if name == "$dict_Eq_Int"
        ));
        let ord = solve(&env, &[], &on("Ord", pair)).unwrap();
        assert!(
            matches!(&ord, Evidence::Instance { name, .. } if name == "$dict_Ord_(,)"),
            "{ord:?}"
        );
        let unit = solve(&env, &[], &on("Ord", Type::Unit)).unwrap();
        assert!(
            matches!(&unit, Evidence::Instance { name, .. } if name == "$dict_Ord_()"),
            "{unit:?}"
        );
        let with_bool = Type::Tuple(vec![Type::Bool, Type::Int]);
        assert!(matches!(
            solve(&env, &[], &on("Ord", with_bool)),
            Err(DictError::NoEvidence(_))
        ));
    }
}
