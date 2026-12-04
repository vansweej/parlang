//! `deriving` clauses: the `Eq`, `Ord` and `Show` instances a top-level
//! `data` declaration asks for, built as ordinary instance declarations
//! that the type checker then checks like hand-written ones (see
//! `check_derived_instances` in `typechecker.rs`).
//!
//! Derived `eq` compares the constructors and then the fields left to
//! right with `==`. Derived `compare` orders the constructors by
//! declaration order and then compares the fields left to right, each once,
//! with the hidden alias `$compare`. Derived `show` prints the constructor
//! name and each field shown by the hidden alias `$show`, separated by
//! spaces; a field text is put in parentheses when it starts with `-` (a
//! negative number) or starts with an uppercase letter and contains a
//! space (a constructor applied to arguments), as Haskell does.
//!
//! Every local name the generated code binds starts with `$drv_`, and the
//! aliases start with `$`; no program can write such names, so no user
//! binding captures them.

use crate::ast::{BinOp, Expr, Pattern, StringNames, TypeAnnotation};
use crate::typechecker::{TypeError, COMPARE_ALIAS, SHOW_ALIAS};

/// A constructor of a data declaration: its name and payload types.
type Ctor = (String, Vec<TypeAnnotation>);

/// The derivable classes, in the order their instances are generated.
const DERIVABLE: [&str; 3] = ["Eq", "Ord", "Show"];

/// The first operand of a derived `eq` or `compare`.
const LEFT: &str = "$drv_x";

/// The second operand of a derived `eq` or `compare`.
const RIGHT: &str = "$drv_y";

/// The value a derived `show` renders, and the parameter of the local
/// constructor index function of a derived `compare`.
const VALUE: &str = "$drv_v";

/// The non-`EQ` result of one field comparison in a derived `compare`.
const ORDER: &str = "$drv_o";

/// The local string append of a derived `show`.
const APPEND: &str = "$drv_app";

/// The local test of a derived `show` for a space in a string.
const SPACED: &str = "$drv_sp";

/// The local function of a derived `show` that parenthesises a field text.
const ARG: &str = "$drv_arg";

/// The local constructor index function of a derived `compare`.
const TAG: &str = "$drv_tag";

/// One generated instance declaration, in the shape of `Decl::Instance`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DerivedInstance {
    /// The class: `Eq`, `Ord` or `Show`.
    pub(crate) class: String,
    /// One `(class, parameter)` constraint per type parameter.
    pub(crate) context: Vec<(String, String)>,
    /// The data type applied to its type parameters.
    pub(crate) head: TypeAnnotation,
    /// The single method of the class and its body.
    pub(crate) methods: Vec<(String, Expr)>,
}

/// Check the `deriving` list `classes` of the data declaration `name` as
/// written: every class is `Eq`, `Ord` or `Show`, and none is listed twice.
///
/// # Errors
///
/// `CannotDerive` naming the first offending class.
pub(crate) fn validate_deriving(name: &str, classes: &[String]) -> Result<(), TypeError> {
    for (index, class) in classes.iter().enumerate() {
        let reason = if classes[..index].contains(class) {
            Some("the class is listed more than once")
        } else if DERIVABLE.contains(&class.as_str()) {
            None
        } else {
            Some("only Eq, Ord and Show can be derived")
        };
        if let Some(reason) = reason {
            return Err(TypeError::CannotDerive {
                class: class.clone(),
                ty: name.to_string(),
                reason: reason.to_string(),
            });
        }
    }
    Ok(())
}

/// The instances that the validated `deriving` list `classes` of the data
/// declaration `name` asks for, in the order `Eq`, `Ord`, `Show` whatever
/// the written order. Derived `show` builds its text with the string
/// constructors `strings`.
pub(crate) fn derive_instances(
    name: &str,
    type_params: &[String],
    constructors: &[Ctor],
    classes: &[String],
    strings: &StringNames,
) -> Vec<DerivedInstance> {
    let head = if type_params.is_empty() {
        TypeAnnotation::Concrete(name.to_string())
    } else {
        let params = type_params
            .iter()
            .map(|param| TypeAnnotation::Var(param.clone()))
            .collect();
        TypeAnnotation::App(name.to_string(), params)
    };
    DERIVABLE
        .into_iter()
        .filter(|class| classes.iter().any(|listed| listed == class))
        .map(|class| {
            let (method, body) = match class {
                "Eq" => ("eq", eq_method(constructors)),
                "Ord" => ("compare", compare_method(constructors)),
                _ => ("show", show_method(constructors, strings)),
            };
            DerivedInstance {
                class: class.to_string(),
                context: type_params
                    .iter()
                    .map(|param| (class.to_string(), param.clone()))
                    .collect(),
                head: head.clone(),
                methods: vec![(method.to_string(), body)],
            }
        })
        .collect()
}

/// The variable `name`.
fn var(name: &str) -> Expr {
    Expr::Var(name.to_string())
}

/// `func arg`.
fn app(func: Expr, arg: Expr) -> Expr {
    Expr::App(Box::new(func), Box::new(arg))
}

/// `fun param -> body`.
fn fun(param: &str, body: Expr) -> Expr {
    Expr::Fun(param.to_string(), None, Box::new(body))
}

/// `if cond then then_branch else else_branch`.
fn if_else(cond: Expr, then_branch: Expr, else_branch: Expr) -> Expr {
    Expr::If(Box::new(cond), Box::new(then_branch), Box::new(else_branch))
}

/// `left op right`.
fn binop(op: BinOp, left: Expr, right: Expr) -> Expr {
    Expr::BinOp(op, Box::new(left), Box::new(right))
}

/// The constructor `ctor` without arguments.
fn nullary(ctor: &str) -> Expr {
    Expr::Constructor(ctor.to_string(), Vec::new())
}

/// `let name = value in body`.
fn let_in(name: &str, value: Expr, body: Expr) -> Expr {
    Expr::Let(name.to_string(), None, Box::new(value), Box::new(body))
}

/// The variable bound to field `index` of the operand `side` (`l` or `r`).
fn field_var(side: char, index: usize) -> String {
    format!("$drv_{side}{index}")
}

/// The pattern `ctor` binding its `arity` fields to the `side` field
/// variables.
fn ctor_pattern(ctor: &str, side: char, arity: usize) -> Pattern {
    let fields = (0..arity)
        .map(|index| Pattern::Var(field_var(side, index)))
        .collect();
    Pattern::Constructor(ctor.to_string(), fields)
}

/// The pattern `(C l0 .., C r0 ..)` on both operands built by `ctor`.
fn both_pattern(ctor: &Ctor) -> Pattern {
    let arity = ctor.1.len();
    Pattern::Tuple(vec![
        ctor_pattern(&ctor.0, 'l', arity),
        ctor_pattern(&ctor.0, 'r', arity),
    ])
}

/// `match (LEFT, RIGHT) with arms`.
fn binary_match(arms: Vec<(Pattern, Expr)>) -> Expr {
    let scrutinee = Expr::Tuple(vec![var(LEFT), var(RIGHT)]);
    Expr::Match(Box::new(scrutinee), arms)
}

/// `fun LEFT -> fun RIGHT -> body`.
fn binary(body: Expr) -> Expr {
    fun(LEFT, fun(RIGHT, body))
}

/// The derived `eq`: one arm per constructor comparing the fields with
/// `==` in an `if` chain, then `_ -> false` when there are several
/// constructors.
fn eq_method(constructors: &[Ctor]) -> Expr {
    let mut arms: Vec<(Pattern, Expr)> = constructors
        .iter()
        .map(|ctor| {
            let body = (0..ctor.1.len())
                .rev()
                .fold(Expr::Bool(true), |rest, index| {
                    let left = var(&field_var('l', index));
                    let right = var(&field_var('r', index));
                    if_else(binop(BinOp::Eq, left, right), rest, Expr::Bool(false))
                });
            (both_pattern(ctor), body)
        })
        .collect();
    if constructors.len() > 1 {
        arms.push((Pattern::Wildcard, Expr::Bool(false)));
    }
    binary(binary_match(arms))
}

/// The derived `compare`: one arm per constructor comparing the fields
/// left to right, each once, as `match COMPARE_ALIAS l r with | EQ -> next`
/// `| ORDER -> ORDER` (`EQ` after the last field), then, with several
/// constructors, `_ ->` the order of the constructor indexes.
fn compare_method(constructors: &[Ctor]) -> Expr {
    let mut arms: Vec<(Pattern, Expr)> = constructors
        .iter()
        .map(|ctor| {
            let body = (0..ctor.1.len()).rev().fold(nullary("EQ"), |rest, index| {
                let left = var(&field_var('l', index));
                let right = var(&field_var('r', index));
                let compared = app(app(var(COMPARE_ALIAS), left), right);
                let outcomes = vec![
                    (Pattern::Constructor("EQ".to_string(), Vec::new()), rest),
                    (Pattern::Var(ORDER.to_string()), var(ORDER)),
                ];
                Expr::Match(Box::new(compared), outcomes)
            });
            (both_pattern(ctor), body)
        })
        .collect();
    if constructors.len() < 2 {
        return binary(binary_match(arms));
    }
    let tag_of = |side: &str| app(var(TAG), var(side));
    let by_tag = if_else(
        binop(BinOp::Lt, tag_of(LEFT), tag_of(RIGHT)),
        nullary("LT"),
        nullary("GT"),
    );
    arms.push((Pattern::Wildcard, by_tag));
    binary(let_in(TAG, tag_function(constructors), binary_match(arms)))
}

/// `fun VALUE -> match VALUE with | C0 _ .. -> 0 | C1 _ .. -> 1 ..`.
fn tag_function(constructors: &[Ctor]) -> Expr {
    let arms: Vec<(Pattern, Expr)> = constructors
        .iter()
        .enumerate()
        .map(|(index, (ctor, fields))| {
            let pattern = Pattern::Constructor(ctor.clone(), vec![Pattern::Wildcard; fields.len()]);
            // Constructor counts are far below `i64::MAX`.
            let tag = i64::try_from(index).unwrap_or(i64::MAX);
            (pattern, Expr::Int(tag))
        })
        .collect();
    fun(VALUE, Expr::Match(Box::new(var(VALUE)), arms))
}

/// The derived `show`: one arm per constructor writing its source name,
/// then a space and the parenthesised-when-needed `SHOW_ALIAS` text of
/// each field, with the local helpers `APPEND`, `SPACED` and `ARG` bound
/// first.
fn show_method(constructors: &[Ctor], strings: &StringNames) -> Expr {
    let arms: Vec<(Pattern, Expr)> = constructors
        .iter()
        .map(|(ctor, fields)| {
            let tail = (0..fields.len()).rev().fold(nil(strings), |rest, index| {
                let shown = app(var(SHOW_ALIAS), var(&field_var('l', index)));
                let joined = app(app(var(APPEND), app(var(ARG), shown)), rest);
                literal(strings, " ", joined)
            });
            let pattern = ctor_pattern(ctor, 'l', fields.len());
            (pattern, literal(strings, source_name(ctor), tail))
        })
        .collect();
    let body = Expr::Match(Box::new(var(VALUE)), arms);
    let body = let_in(ARG, arg_function(strings), body);
    let body = let_in(SPACED, spaced_function(strings), body);
    fun(VALUE, let_in(APPEND, append_function(strings), body))
}

/// The constructor name `ctor` as written in its module: a name the linker
/// renamed to `#<module>.<name>` shows as `<name>`.
fn source_name(ctor: &str) -> &str {
    match ctor.strip_prefix('#') {
        Some(linked) => linked.rsplit('.').next().unwrap_or(linked),
        None => ctor,
    }
}

/// The empty string.
fn nil(strings: &StringNames) -> Expr {
    Expr::Constructor(strings.nil.clone(), Vec::new())
}

/// The chars of `text` followed by the string `tail`.
fn literal(strings: &StringNames, text: &str, tail: Expr) -> Expr {
    text.chars().rev().fold(tail, |rest, c| {
        Expr::Constructor(strings.cons.clone(), vec![Expr::Char(c), rest])
    })
}

/// The pattern of a non-empty string binding its first char to `head` and
/// the rest to `tail`.
fn cons_pattern(strings: &StringNames, head: &str, tail: &str) -> Pattern {
    Pattern::Constructor(
        strings.cons.clone(),
        vec![
            Pattern::Var(head.to_string()),
            Pattern::Var(tail.to_string()),
        ],
    )
}

/// `rec APPEND -> fun $drv_as -> fun $drv_bs -> match $drv_as with`
/// `| Nil -> $drv_bs | Cons $drv_c $drv_cs -> Cons $drv_c (APPEND $drv_cs $drv_bs)`.
fn append_function(strings: &StringNames) -> Expr {
    let rest = app(app(var(APPEND), var("$drv_cs")), var("$drv_bs"));
    let arms = vec![
        (
            Pattern::Constructor(strings.nil.clone(), Vec::new()),
            var("$drv_bs"),
        ),
        (
            cons_pattern(strings, "$drv_c", "$drv_cs"),
            Expr::Constructor(strings.cons.clone(), vec![var("$drv_c"), rest]),
        ),
    ];
    let body = Expr::Match(Box::new(var("$drv_as")), arms);
    Expr::Rec(
        APPEND.to_string(),
        Box::new(fun("$drv_as", fun("$drv_bs", body))),
    )
}

/// `rec SPACED -> fun $drv_u -> match $drv_u with | Nil -> false`
/// `| Cons $drv_k $drv_w -> if $drv_k == ' ' then true else SPACED $drv_w`.
fn spaced_function(strings: &StringNames) -> Expr {
    let is_space = binop(BinOp::Eq, var("$drv_k"), Expr::Char(' '));
    let later = app(var(SPACED), var("$drv_w"));
    let arms = vec![
        (
            Pattern::Constructor(strings.nil.clone(), Vec::new()),
            Expr::Bool(false),
        ),
        (
            cons_pattern(strings, "$drv_k", "$drv_w"),
            if_else(is_space, Expr::Bool(true), later),
        ),
    ];
    let body = Expr::Match(Box::new(var("$drv_u")), arms);
    Expr::Rec(SPACED.to_string(), Box::new(fun("$drv_u", body)))
}

/// `fun $drv_s -> match $drv_s with | Nil -> $drv_s | Cons $drv_h $drv_t ->`
/// the text `$drv_s` in parentheses when `$drv_h` is `-`, or is between
/// `A` and `Z` while `SPACED $drv_t` holds; else `$drv_s` unchanged.
fn arg_function(strings: &StringNames) -> Expr {
    let text = || var("$drv_s");
    let head = || var("$drv_h");
    let wrapped = || {
        let closed = app(
            app(var(APPEND), text()),
            literal(strings, ")", nil(strings)),
        );
        Expr::Constructor(strings.cons.clone(), vec![Expr::Char('('), closed])
    };
    let applied = if_else(app(var(SPACED), var("$drv_t")), wrapped(), text());
    let below_end = if_else(binop(BinOp::Lt, Expr::Char('Z'), head()), text(), applied);
    let upper = if_else(binop(BinOp::Lt, head(), Expr::Char('A')), text(), below_end);
    let body = if_else(binop(BinOp::Eq, head(), Expr::Char('-')), wrapped(), upper);
    let arms = vec![
        (
            Pattern::Constructor(strings.nil.clone(), Vec::new()),
            text(),
        ),
        (cons_pattern(strings, "$drv_h", "$drv_t"), body),
    ];
    fun("$drv_s", Expr::Match(Box::new(text()), arms))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constructors() -> Vec<Ctor> {
        vec![
            ("A".to_string(), Vec::new()),
            (
                "B".to_string(),
                vec![
                    TypeAnnotation::Var("a".to_string()),
                    TypeAnnotation::Concrete("Int".to_string()),
                ],
            ),
        ]
    }

    fn classes(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    }

    fn derived(names: &[&str]) -> Vec<DerivedInstance> {
        let params = vec!["a".to_string()];
        let strings = StringNames::default();
        derive_instances("T", &params, &constructors(), &classes(names), &strings)
    }

    #[test]
    fn instances_follow_the_canonical_order() {
        let instances = derived(&["Show", "Eq", "Ord"]);
        let names: Vec<(&str, &str)> = instances
            .iter()
            .map(|instance| (instance.class.as_str(), instance.methods[0].0.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![("Eq", "eq"), ("Ord", "compare"), ("Show", "show")]
        );
        let head = TypeAnnotation::App("T".to_string(), vec![TypeAnnotation::Var("a".to_string())]);
        for instance in &instances {
            assert_eq!(instance.head, head);
            assert_eq!(
                instance.context,
                vec![(instance.class.clone(), "a".to_string())]
            );
            assert_eq!(instance.methods.len(), 1);
        }
    }

    #[test]
    fn nullary_types_get_a_concrete_head_and_no_context() {
        let strings = StringNames::default();
        let instances = derive_instances("C", &[], &constructors(), &classes(&["Eq"]), &strings);
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].head, TypeAnnotation::Concrete("C".to_string()));
        assert!(instances[0].context.is_empty());
    }

    #[test]
    fn unknown_and_repeated_classes_are_rejected() {
        let error = |class: &str, reason: &str| TypeError::CannotDerive {
            class: class.to_string(),
            ty: "T".to_string(),
            reason: reason.to_string(),
        };
        assert_eq!(
            validate_deriving("T", &classes(&["Functor"])),
            Err(error("Functor", "only Eq, Ord and Show can be derived"))
        );
        assert_eq!(
            validate_deriving("T", &classes(&["Eq", "Show", "Eq"])),
            Err(error("Eq", "the class is listed more than once"))
        );
        assert_eq!(validate_deriving("T", &classes(&["Ord", "Show"])), Ok(()));
    }

    #[test]
    fn single_constructor_types_have_no_fallback_arm() {
        let arms_of = |ctors: &[Ctor]| -> usize {
            let Expr::Fun(_, _, inner) = eq_method(ctors) else {
                panic!("eq is a function");
            };
            let Expr::Fun(_, _, body) = *inner else {
                panic!("eq takes two operands");
            };
            let Expr::Match(_, arms) = *body else {
                panic!("eq matches both operands");
            };
            arms.len()
        };
        let all = constructors();
        assert_eq!(arms_of(&all), 3);
        assert_eq!(arms_of(&all[1..]), 1);
    }

    #[test]
    fn compare_calls_the_hidden_alias_once_per_field() {
        let all = constructors();
        let Expr::Fun(_, _, inner) = compare_method(&all[1..]) else {
            panic!("compare is a function");
        };
        let Expr::Fun(_, _, body) = *inner else {
            panic!("compare takes two operands");
        };
        let Expr::Match(_, arms) = *body else {
            panic!("compare matches both operands");
        };
        assert_eq!(arms.len(), 1);
        let Expr::Match(scrutinee, outcomes) = &arms[0].1 else {
            panic!("the first field is compared by a match");
        };
        let expected = app(app(var(COMPARE_ALIAS), var("$drv_l0")), var("$drv_r0"));
        assert_eq!(**scrutinee, expected);
        assert_eq!(outcomes.len(), 2);
    }

    #[test]
    fn show_text_helpers_build_string_literals() {
        let strings = StringNames::default();
        let expected = Expr::Constructor(
            "Cons".to_string(),
            vec![
                Expr::Char('a'),
                Expr::Constructor(
                    "Cons".to_string(),
                    vec![
                        Expr::Char('b'),
                        Expr::Constructor("Nil".to_string(), Vec::new()),
                    ],
                ),
            ],
        );
        assert_eq!(literal(&strings, "ab", nil(&strings)), expected);
        assert_eq!(source_name("#lib.Some"), "Some");
        assert_eq!(source_name("Some"), "Some");
    }
}
