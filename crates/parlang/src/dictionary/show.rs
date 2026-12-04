//! The built-in `Show` class (TM-8b2): `show : a -> String` at `Int`,
//! `Float`, `Char`, `Bool`, `Ordering` and `Unit`, where `String` is the
//! type string literals have (see `TypeEnv::string_type`).
//!
//! Every `Show` dictionary record holds `show` and then the hidden field
//! `$showList : List a -> String` (the Haskell `showList` trick), which no
//! program can name. The built-in dictionaries are typed `let`s built here
//! from the reserved text primitives `$show_len`, `$show_at`,
//! `$show_str_len` and `$show_str_at`, so both evaluators run the same
//! code: erasure binds them like user instance dictionaries, and Core
//! elaboration registers `$Dict_Show` from the synthetic `Show` class
//! declaration placed before them. The `Char` instance renders a list as a
//! string literal; every other `$showList`, including the one closing
//! each user instance, renders `[x1, x2]` with the element `show`.

use std::collections::BTreeSet;

use super::evidence::{apply_all, dictionary_type_name, evidence_expr, solve, DictError};
use crate::ast::BinOp;
use crate::typechecker::TypeEnv;
use crate::typed_ast::{
    TypedDecl, TypedExpr, TypedExprKind, TypedMatchArm, TypedPattern, TypedPatternKind,
};
use crate::types::{Constraint, Type, TypeScheme, TypeVar};

/// Name of the built-in `Show` class.
pub(super) const SHOW_CLASS: &str = "Show";

/// Name of the `show` method.
const SHOW_METHOD: &str = "show";

/// The hidden dictionary field rendering a list of the instance type.
const SHOW_LIST_FIELD: &str = "$showList";

/// Name prefix of every `Show` instance dictionary.
const SHOW_DICT_PREFIX: &str = "$dict_Show_";

/// The element dictionary parameter of the built-in list dictionary.
const DICT_PARAM: &str = "$d0";

/// Name of the built-in `Ordering` type.
const ORDERING: &str = "Ordering";

/// The built-in `Show` dictionaries, in the order they are declared.
const BUILTIN_SHOW: [&str; 6] = [
    "$dict_Show_Int",
    "$dict_Show_Float",
    "$dict_Show_Char",
    "$dict_Show_Bool",
    "$dict_Show_Ordering",
    "$dict_Show_()",
];

/// The head type of the built-in `Show` dictionary `name`.
fn builtin_head(name: &str) -> Option<Type> {
    match name {
        "$dict_Show_Int" => Some(Type::Int),
        "$dict_Show_Float" => Some(Type::Float),
        "$dict_Show_Char" => Some(Type::Char),
        "$dict_Show_Bool" => Some(Type::Bool),
        "$dict_Show_Ordering" => Some(Type::SumType(ORDERING.to_string(), Vec::new())),
        "$dict_Show_()" => Some(Type::Unit),
        _ => None,
    }
}

/// The dictionary parameter of part `index` of a structural dictionary:
/// `$d0`, `$d1`, and so on.
fn dict_param(index: usize) -> String {
    format!("$d{index}")
}

/// The scheme variable `t<index>` of part `index` of a structural
/// dictionary.
fn part_var(index: usize) -> Type {
    Type::Var(TypeVar(index))
}

/// The dictionary type `$Dict_Show ty`.
fn show_dict_ty(ty: Type) -> Type {
    Type::SumType(dictionary_type_name(SHOW_CLASS), vec![ty])
}

/// The shape of a built-in structural `Show` dictionary.
enum Structure {
    /// A tuple of this arity.
    Tuple(usize),
    /// A record with these field names, sorted.
    Record(Vec<String>),
}

impl Structure {
    /// The shape the dictionary `name` is built for, read back from its
    /// key (see `dictionary_name`): `(,)` for pairs, `{x,y}` for records
    /// with fields `x` and `y`. `None` for any other name.
    fn of_name(name: &str) -> Option<Self> {
        let key = name.strip_prefix(SHOW_DICT_PREFIX)?;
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
            Self::Tuple(arity) => *arity,
            Self::Record(names) => names.len(),
        }
    }

    /// The head type, part `i` at the variable `t<i>`.
    fn head(&self) -> Type {
        match self {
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

    /// The closing text.
    fn close(&self) -> &'static str {
        match self {
            Self::Tuple(_) => ")",
            Self::Record(_) => "}",
        }
    }

    /// Each part of `subject` with the text written before it: the
    /// opening text or a comma, and a record field label.
    fn parts(&self, subject: &TypedExpr) -> Vec<(String, TypedExpr)> {
        match self {
            Self::Tuple(arity) => (0..*arity)
                .map(|index| {
                    let open = if index == 0 { "(" } else { ", " };
                    let proj = TypedExprKind::TupleProj(Box::new(subject.clone()), index);
                    (open.to_string(), node(proj, part_var(index)))
                })
                .collect(),
            Self::Record(names) => names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let open = if index == 0 { "{" } else { ", " };
                    let field = TypedExprKind::FieldAccess(Box::new(subject.clone()), name.clone());
                    (format!("{open}{name}: "), node(field, part_var(index)))
                })
                .collect(),
        }
    }
}

/// A typed node of `kind` at `ty`.
fn node(kind: TypedExprKind, ty: Type) -> TypedExpr {
    TypedExpr { kind, ty }
}

/// The monomorphic variable `name` at `ty`.
fn var(name: &str, ty: Type) -> TypedExpr {
    node(TypedExprKind::Var(name.to_string(), Vec::new()), ty)
}

/// The `Int` literal `value`.
fn int(value: i64) -> TypedExpr {
    node(TypedExprKind::Int(value), Type::Int)
}

/// The `Char` literal `value`.
fn char_lit(value: char) -> TypedExpr {
    node(TypedExprKind::Char(value), Type::Char)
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

/// `rec name -> function`, typed like `function`.
fn rec(name: &str, function: TypedExpr) -> TypedExpr {
    let ty = function.ty.clone();
    node(TypedExprKind::Rec(name.to_string(), Box::new(function)), ty)
}

/// `func arg`.
fn app(func: TypedExpr, arg: TypedExpr) -> TypedExpr {
    apply_all(func, vec![arg])
}

/// The monomorphic scheme of `ty`.
fn mono(ty: Type) -> TypeScheme {
    TypeScheme {
        vars: Vec::new(),
        ty,
        constraints: Vec::new(),
    }
}

/// `let name = value in body`, with `value` monomorphic.
fn let_in(name: &str, value: TypedExpr, body: TypedExpr) -> TypedExpr {
    let ty = body.ty.clone();
    let scheme = mono(value.ty.clone());
    let kind = TypedExprKind::Let(
        name.to_string(),
        None,
        scheme,
        Box::new(value),
        Box::new(body),
    );
    node(kind, ty)
}

/// `match scrutinee with arms`, of type `ty`.
fn match_on(scrutinee: TypedExpr, arms: Vec<TypedMatchArm>, ty: Type) -> TypedExpr {
    node(TypedExprKind::Match(Box::new(scrutinee), arms), ty)
}

/// A match arm on the nullary constructor `ctor` of type `ty`.
fn nullary_arm(ctor: &str, ty: Type, body: TypedExpr) -> TypedMatchArm {
    TypedMatchArm {
        pattern: TypedPattern {
            kind: TypedPatternKind::Constructor(ctor.to_string(), Vec::new()),
            ty,
        },
        bindings: Vec::new(),
        body,
    }
}

/// The variable pattern `name` at `ty`.
fn var_pattern(name: &str, ty: Type) -> TypedPattern {
    TypedPattern {
        kind: TypedPatternKind::Var(name.to_string()),
        ty,
    }
}

/// The string type of a program: its list type and that type's
/// constructors, as string literals of the program desugar to them.
struct Strings {
    /// The list type constructor, e.g. `List`.
    owner: String,
    /// Linked name of the cons constructor.
    cons_name: String,
    /// Linked name of the empty-list constructor.
    nil_name: String,
}

impl Strings {
    /// The string type of the program last checked in `env`, if any.
    fn of(env: &TypeEnv) -> Option<Self> {
        let Type::SumType(owner, _) = env.string_type()? else {
            return None;
        };
        let names = env.strings();
        Some(Self {
            owner,
            cons_name: names.cons.clone(),
            nil_name: names.nil.clone(),
        })
    }

    /// The list type at element type `elem`.
    fn list(&self, elem: Type) -> Type {
        Type::SumType(self.owner.clone(), vec![elem])
    }

    /// The string type: the list type at `Char`.
    fn string(&self) -> Type {
        self.list(Type::Char)
    }

    /// The empty list at element type `elem`.
    fn nil(&self, elem: Type) -> TypedExpr {
        let ty = self.list(elem);
        node(
            TypedExprKind::Constructor(self.nil_name.clone(), Vec::new()),
            ty,
        )
    }

    /// The list `head` followed by `tail`.
    fn cons(&self, head: TypedExpr, tail: TypedExpr) -> TypedExpr {
        let ty = tail.ty.clone();
        node(
            TypedExprKind::Constructor(self.cons_name.clone(), vec![head, tail]),
            ty,
        )
    }

    /// The chars of `text` followed by the string `tail`.
    fn literal(&self, text: &str, tail: TypedExpr) -> TypedExpr {
        text.chars()
            .rev()
            .fold(tail, |acc, c| self.cons(char_lit(c), acc))
    }

    /// The string literal `text`.
    fn text(&self, text: &str) -> TypedExpr {
        self.literal(text, self.nil(Type::Char))
    }

    /// A match arm on the empty list at element type `elem`.
    fn nil_arm(&self, elem: Type, body: TypedExpr) -> TypedMatchArm {
        nullary_arm(&self.nil_name, self.list(elem), body)
    }

    /// A match arm on a non-empty list at element type `elem`, binding its
    /// first element to `head` and the rest to `tail`.
    fn cons_arm(&self, elem: Type, head: &str, tail: &str, body: TypedExpr) -> TypedMatchArm {
        let list_ty = self.list(elem.clone());
        let args = vec![
            var_pattern(head, elem.clone()),
            var_pattern(tail, list_ty.clone()),
        ];
        TypedMatchArm {
            pattern: TypedPattern {
                kind: TypedPatternKind::Constructor(self.cons_name.clone(), args),
                ty: list_ty.clone(),
            },
            bindings: vec![(head.to_string(), elem), (tail.to_string(), list_ty)],
            body,
        }
    }

    /// The text of `subject` by the primitives `len` and `at`, followed by
    /// the string `tail`:
    /// `(rec $go -> fun $i -> if $i == len subject then tail else Cons (at subject $i) ($go ($i + 1))) 0`.
    fn text_loop(&self, len: &str, at: &str, subject: &TypedExpr, tail: TypedExpr) -> TypedExpr {
        let string_ty = self.string();
        let index = || var("$i", Type::Int);
        let length = node(
            TypedExprKind::Constructor(len.to_string(), vec![subject.clone()]),
            Type::Int,
        );
        let done = node(
            TypedExprKind::BinOp(BinOp::Eq, Box::new(index()), Box::new(length)),
            Type::Bool,
        );
        let next = node(
            TypedExprKind::BinOp(BinOp::Add, Box::new(index()), Box::new(int(1))),
            Type::Int,
        );
        let current = node(
            TypedExprKind::Constructor(at.to_string(), vec![subject.clone(), index()]),
            Type::Char,
        );
        let step = app(var("$go", fun_ty(Type::Int, string_ty.clone())), next);
        let body = node(
            TypedExprKind::If(
                Box::new(done),
                Box::new(tail),
                Box::new(self.cons(current, step)),
            ),
            string_ty,
        );
        app(rec("$go", fun("$i", Type::Int, body)), int(0))
    }

    /// The built-in `show` function at `head`, or `None` when `head` has
    /// no built-in `Show` instance.
    fn show_function(&self, head: &Type) -> Option<TypedExpr> {
        let subject = var("$v", head.clone());
        let body = match head {
            Type::Int | Type::Float | Type::Char => {
                self.text_loop("$show_len", "$show_at", &subject, self.nil(Type::Char))
            }
            Type::Bool => node(
                TypedExprKind::If(
                    Box::new(subject),
                    Box::new(self.text("true")),
                    Box::new(self.text("false")),
                ),
                self.string(),
            ),
            Type::Unit => self.text("()"),
            Type::SumType(name, args) if name == ORDERING && args.is_empty() => {
                self.ordering_text(subject)
            }
            _ => return None,
        };
        Some(fun("$v", head.clone(), body))
    }

    /// The constructor name of the `Ordering` value `subject` as a string.
    fn ordering_text(&self, subject: TypedExpr) -> TypedExpr {
        let ordering = subject.ty.clone();
        let arms = ["LT", "EQ", "GT"]
            .into_iter()
            .map(|ctor| nullary_arm(ctor, ordering.clone(), self.text(ctor)))
            .collect();
        match_on(subject, arms, self.string())
    }

    /// String append: `rec $app -> fun $as -> fun $bs -> match $as with`
    /// `| Nil -> $bs | Cons $c $cs -> Cons $c ($app $cs $bs)`.
    fn append_function(&self) -> TypedExpr {
        let string_ty = self.string();
        let append_ty = fun_ty(
            string_ty.clone(),
            fun_ty(string_ty.clone(), string_ty.clone()),
        );
        let rest = app(
            app(var("$app", append_ty), var("$cs", string_ty.clone())),
            var("$bs", string_ty.clone()),
        );
        let arms = vec![
            self.nil_arm(Type::Char, var("$bs", string_ty.clone())),
            self.cons_arm(
                Type::Char,
                "$c",
                "$cs",
                self.cons(var("$c", Type::Char), rest),
            ),
        ];
        let body = match_on(var("$as", string_ty.clone()), arms, string_ty.clone());
        rec(
            "$app",
            fun("$as", string_ty.clone(), fun("$bs", string_ty, body)),
        )
    }

    /// A `$showList` rendering `[x1, x2]` (`[]` when empty) with
    /// `elem_show`, a `show` function at `elem`.
    fn bracket_list(&self, elem: &Type, elem_show: TypedExpr) -> TypedExpr {
        let string_ty = self.string();
        let list_ty = self.list(elem.clone());
        let append_ty = fun_ty(
            string_ty.clone(),
            fun_ty(string_ty.clone(), string_ty.clone()),
        );
        let shown_ty = elem_show.ty.clone();
        let join = |left: TypedExpr, right: TypedExpr| {
            app(app(var("$append", append_ty.clone()), left), right)
        };
        let show_item = |name: &str| app(var("$shown", shown_ty.clone()), var(name, elem.clone()));
        let walker_ty = fun_ty(list_ty.clone(), string_ty.clone());
        let later = app(var("$more", walker_ty), var("$zs", list_ty.clone()));
        let item = self.literal(", ", join(show_item("$y"), later));
        let walker_arms = vec![
            self.nil_arm(elem.clone(), self.text("]")),
            self.cons_arm(elem.clone(), "$y", "$zs", item),
        ];
        let walker_body = match_on(var("$ys", list_ty.clone()), walker_arms, string_ty.clone());
        let walker = rec("$more", fun("$ys", list_ty.clone(), walker_body));
        let tail = app(walker, var("$rest", list_ty.clone()));
        let first = self.cons(char_lit('['), join(show_item("$x"), tail));
        let arms = vec![
            self.nil_arm(elem.clone(), self.text("[]")),
            self.cons_arm(elem.clone(), "$x", "$rest", first),
        ];
        let body = match_on(var("$xs", list_ty.clone()), arms, string_ty);
        let body = let_in(
            "$shown",
            elem_show,
            let_in("$append", self.append_function(), body),
        );
        fun("$xs", list_ty, body)
    }

    /// The `$showList` of the built-in `Char` instance: the string literal
    /// form, a double quote, then each char escaped by `$show_str_len` and
    /// `$show_str_at`, then a closing double quote.
    fn string_list(&self) -> TypedExpr {
        let string_ty = self.string();
        let walker_ty = fun_ty(string_ty.clone(), string_ty.clone());
        let rest = app(var("$walk", walker_ty), var("$cs", string_ty.clone()));
        let escaped = self.text_loop(
            "$show_str_len",
            "$show_str_at",
            &var("$c", Type::Char),
            rest,
        );
        let arms = vec![
            self.nil_arm(Type::Char, self.text("\"")),
            self.cons_arm(Type::Char, "$c", "$cs", escaped),
        ];
        let walker_body = match_on(var("$ys", string_ty.clone()), arms, string_ty.clone());
        let walker = rec("$walk", fun("$ys", string_ty.clone(), walker_body));
        let quoted = self.cons(char_lit('"'), app(walker, var("$xs", string_ty.clone())));
        fun("$xs", string_ty, quoted)
    }

    /// The `let` of the built-in `Show` dictionary `name`: a record of
    /// `show` and `$showList` at its head type.
    fn builtin_dictionary(&self, name: &str) -> Option<TypedDecl> {
        let head = builtin_head(name)?;
        let show = self.show_function(&head)?;
        let show_list = if head == Type::Char {
            self.string_list()
        } else {
            self.bracket_list(&head, show.clone())
        };
        let dict_ty = Type::SumType(dictionary_type_name(SHOW_CLASS), vec![head]);
        let fields = vec![
            (SHOW_METHOD.to_string(), show),
            (SHOW_LIST_FIELD.to_string(), show_list),
        ];
        let record = node(TypedExprKind::Record(fields), dict_ty.clone());
        Some(TypedDecl::Let {
            name: name.to_string(),
            ty_ann: None,
            scheme: mono(dict_ty),
            value: Box::new(record),
            doc: None,
        })
    }

    /// The synthetic `Show` class declaration that Core elaboration
    /// registers `$Dict_Show` from: `show` at the string type, then
    /// `$showList`. `None` while `env` has no `show` method.
    fn class_decl(&self, env: &TypeEnv) -> Option<TypedDecl> {
        let info = env.class_info(SHOW_CLASS)?;
        let (_, show) = info
            .methods
            .iter()
            .find(|(method, _)| method == SHOW_METHOD)?;
        let param = show.vars.first()?.clone();
        let show_list = TypeScheme {
            vars: show.vars.clone(),
            ty: fun_ty(self.list(Type::Var(param)), self.string()),
            constraints: show.constraints.clone(),
        };
        Some(TypedDecl::Class {
            name: SHOW_CLASS.to_string(),
            param: info.param.clone(),
            param_kind: info.param_kind.clone(),
            methods: vec![
                (SHOW_METHOD.to_string(), show.clone()),
                (SHOW_LIST_FIELD.to_string(), show_list),
            ],
            superclasses: Vec::new(),
            doc: None,
        })
    }

    /// Whether `decl` declares the data type of the cons constructor.
    fn declares_cons(&self, decl: &TypedDecl) -> bool {
        matches!(
            decl,
            TypedDecl::Data { constructors, .. }
                if constructors.iter().any(|(ctor, _)| *ctor == self.cons_name)
        )
    }

    /// The name of the built-in list dictionary, `$dict_Show_<owner>`.
    fn list_dictionary_name(&self) -> String {
        format!("{SHOW_DICT_PREFIX}{}", self.owner)
    }

    /// The `let` of the built-in dictionary of `Show a => Show (Owner a)`,
    /// shaped like the dictionary of a user context instance:
    /// `fun $d0 -> { show = $d0.$showList; $showList = brackets }`. A list
    /// shows through the `$showList` of its element dictionary, and its own
    /// `$showList` renders `[x1, x2]` with the list `show`, taken from the
    /// dictionary itself at the same variable `t0`.
    fn list_dictionary(&self) -> TypedDecl {
        let param = TypeVar(0);
        let elem = Type::Var(param.clone());
        let list_ty = self.list(elem.clone());
        let name = self.list_dictionary_name();
        let elem_dict_ty = Type::SumType(dictionary_type_name(SHOW_CLASS), vec![elem.clone()]);
        let dict_ty = Type::SumType(dictionary_type_name(SHOW_CLASS), vec![list_ty.clone()]);
        let elem_dict = || var(DICT_PARAM, elem_dict_ty.clone());
        let show = node(
            TypedExprKind::FieldAccess(Box::new(elem_dict()), SHOW_LIST_FIELD.to_string()),
            fun_ty(list_ty.clone(), self.string()),
        );
        let itself = node(
            TypedExprKind::Var(name.clone(), vec![elem]),
            fun_ty(elem_dict_ty.clone(), dict_ty.clone()),
        );
        let own_show = node(
            TypedExprKind::FieldAccess(Box::new(app(itself, elem_dict())), SHOW_METHOD.to_string()),
            fun_ty(list_ty.clone(), self.string()),
        );
        let show_list = self.bracket_list(&list_ty, own_show);
        let fields = vec![
            (SHOW_METHOD.to_string(), show),
            (SHOW_LIST_FIELD.to_string(), show_list),
        ];
        let record = node(TypedExprKind::Record(fields), dict_ty);
        let value = fun(DICT_PARAM, elem_dict_ty, record);
        TypedDecl::Let {
            name,
            ty_ann: None,
            scheme: TypeScheme {
                vars: vec![param],
                ty: value.ty.clone(),
                constraints: Vec::new(),
            },
            value: Box::new(value),
            doc: None,
        }
    }

    /// The `show` function of the structural dictionary for `shape` at
    /// `head`: the opening text, each part shown by the `show` of its
    /// dictionary parameter `$d<i>` after its separator and label, then
    /// the closing text, joined with a local `$append`.
    fn structural_show(&self, shape: &Structure, head: &Type) -> TypedExpr {
        let string_ty = self.string();
        let append_ty = fun_ty(
            string_ty.clone(),
            fun_ty(string_ty.clone(), string_ty.clone()),
        );
        let subject = var("$v", head.clone());
        let body = shape.parts(&subject).into_iter().enumerate().rev().fold(
            self.text(shape.close()),
            |tail, (index, (label, part))| {
                let part_ty = part.ty.clone();
                let dict = var(&dict_param(index), show_dict_ty(part_ty.clone()));
                let part_show = node(
                    TypedExprKind::FieldAccess(Box::new(dict), SHOW_METHOD.to_string()),
                    fun_ty(part_ty, string_ty.clone()),
                );
                let shown = app(part_show, part);
                let joined = app(app(var("$append", append_ty.clone()), shown), tail);
                self.literal(&label, joined)
            },
        );
        fun(
            "$v",
            head.clone(),
            let_in("$append", self.append_function(), body),
        )
    }

    /// The `let` of the built-in structural `Show` dictionary `name` for
    /// `shape`: `fun $d0 -> .. -> let $own_show = show in` the record of
    /// `show` and `$showList`, one dictionary parameter per part at the
    /// scheme variables `t0`, `t1`, ... in part order. The let-bound
    /// `show` serves both fields, so the dictionary never references
    /// itself.
    fn structural_dictionary(&self, name: &str, shape: &Structure) -> TypedDecl {
        let head = shape.head();
        let show = self.structural_show(shape, &head);
        let own_show = || var("$own_show", show.ty.clone());
        let fields = vec![
            (SHOW_METHOD.to_string(), own_show()),
            (
                SHOW_LIST_FIELD.to_string(),
                self.bracket_list(&head, own_show()),
            ),
        ];
        let record = node(TypedExprKind::Record(fields), show_dict_ty(head.clone()));
        let body = let_in("$own_show", show, record);
        let value = (0..shape.arity()).rev().fold(body, |inner, index| {
            fun(&dict_param(index), show_dict_ty(part_var(index)), inner)
        });
        TypedDecl::Let {
            name: name.to_string(),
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
}

/// Every variable name `expr` mentions, added to `out`.
pub(super) fn collect_vars(expr: &TypedExpr, out: &mut BTreeSet<String>) {
    match &expr.kind {
        TypedExprKind::Var(name, _) => {
            out.insert(name.clone());
        }
        TypedExprKind::Int(_)
        | TypedExprKind::Bool(_)
        | TypedExprKind::Char(_)
        | TypedExprKind::Float(_) => {}
        TypedExprKind::BinOp(_, left, right)
        | TypedExprKind::App(left, right)
        | TypedExprKind::Let(_, _, _, left, right) => {
            collect_vars(left, out);
            collect_vars(right, out);
        }
        TypedExprKind::If(cond, then_branch, else_branch) => {
            collect_vars(cond, out);
            collect_vars(then_branch, out);
            collect_vars(else_branch, out);
        }
        TypedExprKind::Fun(_, _, inner)
        | TypedExprKind::Rec(_, inner)
        | TypedExprKind::TupleProj(inner, _)
        | TypedExprKind::TypeAlias(_, _, inner)
        | TypedExprKind::FieldAccess(inner, _)
        | TypedExprKind::TypeDef { body: inner, .. } => collect_vars(inner, out),
        TypedExprKind::Match(scrutinee, arms) => {
            collect_vars(scrutinee, out);
            for arm in arms {
                collect_vars(&arm.body, out);
            }
        }
        TypedExprKind::Tuple(items) | TypedExprKind::Constructor(_, items) => {
            for item in items {
                collect_vars(item, out);
            }
        }
        TypedExprKind::Record(fields) => {
            for (_, value) in fields {
                collect_vars(value, out);
            }
        }
    }
}

/// `decls` of a dictionary-translated program with the built-in `Show`
/// declarations it needs. When the program uses `show` (`method_uses`),
/// declares a `Show` instance dictionary, or references a built-in `Show`
/// dictionary (in `decls` or `body`), the synthetic `Show` class and the
/// referenced built-in dictionaries go right after the declaration of the
/// string type, or first when this program does not declare it.
/// Unchanged otherwise, and without a string type.
pub(super) fn with_builtin_show(
    env: &TypeEnv,
    method_uses: &[String],
    mut decls: Vec<TypedDecl>,
    body: Option<&TypedExpr>,
) -> Vec<TypedDecl> {
    let Some(strings) = Strings::of(env) else {
        return decls;
    };
    let mut used = BTreeSet::new();
    for decl in &decls {
        if let TypedDecl::Let { value, .. } = decl {
            collect_vars(value, &mut used);
        }
    }
    if let Some(body) = body {
        collect_vars(body, &mut used);
    }
    let mut builtins: Vec<TypedDecl> = BUILTIN_SHOW
        .into_iter()
        .filter(|name| used.contains(*name))
        .filter_map(|name| strings.builtin_dictionary(name))
        .collect();
    let list_name = strings.list_dictionary_name();
    let list_seeded = env.show_list_owner() == Some(strings.owner.as_str());
    if list_seeded && used.contains(&list_name) {
        builtins.push(strings.list_dictionary());
    }
    builtins.extend(used.iter().filter_map(|name| {
        let shape = Structure::of_name(name)?;
        Some(strings.structural_dictionary(name, &shape))
    }));
    let instance = decls.iter().any(
        |decl| matches!(decl, TypedDecl::Let { name, .. } if name.starts_with(SHOW_DICT_PREFIX)),
    );
    let uses_show = method_uses.iter().any(|name| name == SHOW_METHOD);
    if builtins.is_empty() && !instance && !uses_show {
        return decls;
    }
    let Some(class) = strings.class_decl(env) else {
        return decls;
    };
    let at = decls
        .iter()
        .position(|decl| strings.declares_cons(decl))
        .map_or(0, |index| index + 1);
    let rest = decls.split_off(at);
    decls.push(class);
    decls.extend(builtins);
    decls.extend(rest);
    decls
}

/// The `$showList` field closing the dictionary of a user `Show` instance
/// at `head`: the `[x1, x2]` rendering with the `show` of the instance's
/// own dictionary, solved under the instance context `givens`, so the
/// field references its dictionary like a recursive method body. `None`
/// without a string type.
///
/// # Errors
///
/// A `DictError` from solving the instance's own `Show` constraint.
pub(super) fn show_list_field(
    env: &TypeEnv,
    head: &Type,
    givens: &[(Constraint, String)],
) -> Result<Option<(String, TypedExpr)>, DictError> {
    let Some(strings) = Strings::of(env) else {
        return Ok(None);
    };
    let wanted = Constraint {
        class: SHOW_CLASS.to_string(),
        args: vec![head.clone()],
    };
    let dict = evidence_expr(env, &solve(env, givens, &wanted)?)?;
    let show_ty = fun_ty(head.clone(), strings.string());
    let own_show = node(
        TypedExprKind::FieldAccess(Box::new(dict), SHOW_METHOD.to_string()),
        show_ty,
    );
    let field = strings.bracket_list(head, own_show);
    Ok(Some((SHOW_LIST_FIELD.to_string(), field)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{Expr, Program};
    use crate::dictionary::{erase_program, insert_dictionaries};
    use crate::eval::{eval_program, Environment, Value};
    use crate::parser::parse_program;
    use crate::typechecker::typecheck_program_typed_with_env;
    use crate::typed_ast::TypedProgram;

    /// Declares the `List` type string literals have.
    const STRING_LIST: &str = "data List a = Nil | Cons a (List a);\n";

    /// `Red` and `Green` with a user `Show` instance.
    const COLOR_SHOW: &str = "data Color = Red | Green;\ninstance Show Color where { show = fun c -> (match c with | Red -> \"Red\" | Green -> \"Green\") };\n";

    /// `source` after `STRING_LIST`, type-checked and dictionary-translated.
    fn translate(source: &str) -> TypedProgram {
        let parsed = parse_program(&format!("{STRING_LIST}{source}")).expect("parses");
        let mut env = TypeEnv::new();
        let typed = typecheck_program_typed_with_env(&parsed, &mut env).expect("type checks");
        insert_dictionaries(&typed, &env).expect("dictionaries inserted")
    }

    /// A surface `List Char` value as a Rust string.
    fn text_of(value: &Value) -> Option<String> {
        let mut out = String::new();
        let mut current = value;
        loop {
            let Value::Variant(ctor, args) = current else {
                return None;
            };
            match (ctor.as_str(), args.as_slice()) {
                ("Nil", []) => return Some(out),
                ("Cons", [Value::Char(c), rest]) => {
                    out.push(*c);
                    current = rest;
                }
                _ => return None,
            }
        }
    }

    /// The string the erased `program` evaluates to on the surface.
    fn run(program: &Program) -> String {
        let value = eval_program(program, &Environment::new()).expect("evaluates");
        text_of(&value).unwrap_or_else(|| format!("not a string: {value}"))
    }

    /// The string `source` shows on the surface evaluator.
    fn shown(source: &str) -> String {
        run(&erase_program(&translate(source)).expect("erases"))
    }

    /// `$showList` of the dictionary `dict` of the program `source`,
    /// applied to the list of `items`, on the surface evaluator.
    fn show_list(source: &str, dict: &str, items: Vec<Expr>) -> String {
        let mut erased = erase_program(&translate(source)).expect("erases");
        let nil = Expr::Constructor("Nil".to_string(), Vec::new());
        let list = items.into_iter().rev().fold(nil, |tail, item| {
            Expr::Constructor("Cons".to_string(), vec![item, tail])
        });
        let select = Expr::FieldAccess(
            Box::new(Expr::Var(dict.to_string())),
            SHOW_LIST_FIELD.to_string(),
        );
        erased.body = Some(Expr::App(Box::new(select), Box::new(list)));
        run(&erased)
    }

    #[test]
    fn builtin_instances_show_their_texts() {
        let cases = [
            ("show 42", "42"),
            ("show (0 - 3)", "-3"),
            ("show 1.0", "1.0"),
            ("show 2.5", "2.5"),
            ("show 'a'", "'a'"),
            ("show '\\n'", "'\\n'"),
            ("show true", "true"),
            ("show false", "false"),
            ("show (compare 1 2)", "LT"),
            ("show (compare 2 2)", "EQ"),
            ("show ()", "()"),
        ];
        for (source, expected) in cases {
            assert_eq!(shown(source), expected, "{source}");
        }
    }

    #[test]
    fn user_instances_and_constrained_functions_show() {
        assert_eq!(shown(&format!("{COLOR_SHOW}show Green")), "Green");
        let both =
            "let f = fun x -> show x;\nlet both = fun b -> if b then f 1 else f 'c';\nboth false";
        assert_eq!(shown(both), "'c'");
        let nested = "let f = fun x -> show x;\nlet g = fun n -> f (n + 1);\ng 41";
        assert_eq!(shown(nested), "42");
    }

    #[test]
    fn show_list_renders_brackets_and_string_literals() {
        let ints = vec![Expr::Int(1), Expr::Int(2)];
        assert_eq!(show_list("show 0", "$dict_Show_Int", ints), "[1, 2]");
        assert_eq!(show_list("show 0", "$dict_Show_Int", Vec::new()), "[]");
        let bools = vec![Expr::Bool(true)];
        assert_eq!(show_list("show false", "$dict_Show_Bool", bools), "[true]");
        let chars = vec![Expr::Char('h'), Expr::Char('i'), Expr::Char('"')];
        assert_eq!(
            show_list("show 'x'", "$dict_Show_Char", chars),
            "\"hi\\\"\""
        );
        let colors = vec![
            Expr::Constructor("Red".to_string(), Vec::new()),
            Expr::Constructor("Green".to_string(), Vec::new()),
        ];
        let source = format!("{COLOR_SHOW}show Red");
        assert_eq!(
            show_list(&source, "$dict_Show_Color", colors),
            "[Red, Green]"
        );
    }

    #[test]
    fn show_declarations_are_added_only_when_needed() {
        let plain = translate("1 + 1");
        assert!(!plain
            .decls
            .iter()
            .any(|decl| matches!(decl, TypedDecl::Class { .. })));
        let used = translate("show 1");
        let names: Vec<&str> = used
            .decls
            .iter()
            .map(|decl| match decl {
                TypedDecl::Data { name, .. }
                | TypedDecl::Class { name, .. }
                | TypedDecl::Let { name, .. } => name.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(names, vec!["List", "Show", "$dict_Show_Int"]);
    }

    #[test]
    fn lists_show_through_their_element_dictionaries() {
        let cases = [
            ("show \"hi\"", "\"hi\""),
            ("show (Cons 1 (Cons 2 Nil))", "[1, 2]"),
            ("show (if true then Nil else Cons 1 Nil)", "[]"),
            (
                "show (Cons (Cons 1 Nil) (Cons (Cons 2 (Cons 3 Nil)) Nil))",
                "[[1], [2, 3]]",
            ),
            ("show (Cons \"a\" (Cons \"b\" Nil))", "[\"a\", \"b\"]"),
            ("show (Cons true Nil)", "[true]"),
            ("let f = fun x -> show (Cons x Nil);\nf 'c'", "\"c\""),
            ("let g = fun xs -> show xs;\ng (Cons 7 Nil)", "[7]"),
        ];
        for (source, expected) in cases {
            assert_eq!(shown(source), expected, "{source}");
        }
        let boxed = "data Box a = MkBox a;\ninstance Show a => Show (Box a) where { show = fun b -> (match b with | MkBox x -> show (Cons x Nil)) };\nshow (MkBox 5)";
        assert_eq!(shown(boxed), "[5]");
    }

    #[test]
    fn list_dictionary_follows_the_builtins_it_needs() {
        let used = translate("show \"hi\"");
        let names: Vec<&str> = used
            .decls
            .iter()
            .map(|decl| match decl {
                TypedDecl::Data { name, .. }
                | TypedDecl::Class { name, .. }
                | TypedDecl::Let { name, .. } => name.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(
            names,
            vec!["List", "Show", "$dict_Show_Char", "$dict_Show_List"]
        );
        let shaped = used.decls.iter().any(|decl| {
            matches!(
                decl,
                TypedDecl::Let { name, scheme, value, .. }
                    if name == "$dict_Show_List"
                        && scheme.vars.len() == 1
                        && matches!(value.kind, TypedExprKind::Fun(..))
            )
        });
        assert!(shaped);
    }

    #[test]
    fn tuples_and_records_show_their_parts() {
        let cases = [
            ("show (1, true)", "(1, true)"),
            ("show (1, \"a\", 'c')", "(1, \"a\", 'c')"),
            ("show { y: false, x: 1 }", "{x: 1, y: false}"),
            (
                "show (Cons (1, true) (Cons (2, false) Nil))",
                "[(1, true), (2, false)]",
            ),
            ("show ((1, 2), { a: (Cons 1 Nil) })", "((1, 2), {a: [1]})"),
            ("show { name: \"ab\", age: 3 }", "{age: 3, name: \"ab\"}"),
            (
                "let f = fun a -> fun b -> show (a, b);\nf 'x' ()",
                "('x', ())",
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(shown(source), expected, "{source}");
        }
        assert_eq!(
            shown(&format!("{COLOR_SHOW}show {{ c: Red, n: (1, Green) }}")),
            "{c: Red, n: (1, Green)}"
        );
        let used = translate("show (Cons (1, true) Nil)");
        let names: Vec<&str> = used
            .decls
            .iter()
            .filter_map(|decl| match decl {
                TypedDecl::Let { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            names,
            vec![
                "$dict_Show_Int",
                "$dict_Show_Bool",
                "$dict_Show_List",
                "$dict_Show_(,)"
            ]
        );
    }
}
