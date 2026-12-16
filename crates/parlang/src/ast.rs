/// Abstract Syntax Tree definitions for the `ParLang` language
///
/// This module defines the Abstract Syntax Tree (AST) structure for `ParLang`,
/// representing the parsed structure of programs before evaluation or type checking.
///
/// # Overview
///
/// The AST consists of several key types:
///
/// - **`Expr`**: Core expression type representing all language constructs (literals,
///   variables, functions, applications, conditionals, pattern matching, etc.)
/// - **`Pattern`**: Patterns used in pattern matching and destructuring
/// - **`Literal`**: Primitive literal values in patterns (integers, booleans, characters)
/// - **`TypeExpr`**: Type expressions for type aliases
/// - **`TypeAnnotation`**: Type annotations for sum type definitions and for
///   annotated `Let` and `Fun` bindings
/// - **`BinOp`**: Binary operators for arithmetic and comparison
///
/// # Expression Types
///
/// The language supports:
/// - Literals: `Int(i64)`, `Bool(bool)`, `Char(char)`, `Float(f64)`
/// - Variables: `Var(String)`
/// - Functions: `Fun(param, ty_ann, body)`
/// - Applications: `App(func, arg)`
/// - Recursion: `Rec(name, body)`, where `body` begins with a `Fun` whose parameter is
///   peeled by the evaluator when it creates the recursive closure
/// - Let bindings: `Let(name, ty_ann, value, body)`
/// - Conditionals: `If(cond, then_expr, else_expr)`
/// - Binary operations: `BinOp(op, left, right)`
/// - Pattern matching: `Match(expr, arms)`
/// - Tuples: `Tuple(elements)`
/// - Tuple projection: `TupleProj(tuple, index)`
/// - Records: `Record(fields)`
/// - Field access: `FieldAccess(record, field)`
/// - Type aliases: `TypeAlias(name, type_expr, body)`
/// - Data types: `TypeDef { name, type_params, constructors, body }`
/// - Constructors: `Constructor(name, args)`
///
/// # Pattern Matching
///
/// Patterns support:
/// - Literal patterns: `Pattern::Literal(lit)`
/// - Variable binding: `Pattern::Var(name)`
/// - Wildcards: `Pattern::Wildcard`
/// - Tuples: `Pattern::Tuple(patterns)`
/// - Records: `Pattern::Record(fields)` with partial matching
/// - Constructors: `Pattern::Constructor(name, args)`
///
/// # Example
///
/// ```text
/// let x = 42 in x + 1
/// ```
///
/// Is represented as:
///
/// ```text
/// Let("x", None,
///     Expr::Int(42),
///     BinOp(Add, Var("x"), Expr::Int(1)))
/// ```
use crate::fixity::Assoc;
use std::fmt;

/// Literal values for pattern matching
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Literal {
    /// Integer literal
    Int(i64),
    /// Boolean literal
    Bool(bool),
    /// Character literal
    Char(char),
}

/// Pattern for pattern matching
#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    /// Literal pattern: 0, 1, true, false
    Literal(Literal),
    /// Variable pattern: binds the value to a name (x, n, acc)
    Var(String),
    /// Wildcard pattern: _ (matches anything without binding)
    Wildcard,
    /// Tuple pattern: (p1, p2, p3)
    Tuple(Vec<Pattern>),
    /// Record pattern: { field1: pattern1, field2: pattern2, ... }
    /// Can be partial (only match some fields)
    Record(Vec<(String, Pattern)>),

    /// Constructor pattern: Some x, Cons head tail, Left value
    Constructor(String, Vec<Pattern>),
}

/// Type expressions for type aliases
#[derive(Debug, Clone, PartialEq)]
pub enum TypeExpr {
    /// Integer type: Int
    Int,
    /// Boolean type: Bool
    Bool,
    /// Function type: T1 -> T2
    Fun(Box<TypeExpr>, Box<TypeExpr>),
    /// Type alias reference: Name
    Alias(String),
}

/// Type annotations for sum type definitions
#[derive(Debug, Clone, PartialEq)]
pub enum TypeAnnotation {
    /// Concrete type: Int, Bool
    Concrete(String),
    /// Type variable: a, b, t
    Var(String),
    /// Function type: a -> b
    Fun(Box<TypeAnnotation>, Box<TypeAnnotation>),
    /// Applied type: Option Int, List a
    App(String, Vec<TypeAnnotation>),
    /// Applied type variable: `f a`, a type variable applied to one or more
    /// arguments (higher-kinded use)
    VarApp(String, Vec<TypeAnnotation>),
}

/// The members listed after a type or class name in an export or import item.
///
/// For a type, `T` names the type alone (abstract: no constructors), `T(..)`
/// adds every constructor and `T(A, B)` the listed ones. For a class, `C` and
/// `C(..)` both name the class with all its methods, and `C(m, (<+>))` only
/// the listed methods. An empty list `T()` parses as `NameOnly`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Members {
    /// Only the name: an abstract type, or a class with all its methods.
    NameOnly,
    /// The name and every constructor or method (`T(..)`).
    All,
    /// The name and the listed constructors or methods; operators are stored
    /// without parentheses.
    Listed(Vec<String>),
}

/// One entry of an import item list or of an export list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportItem {
    /// A value such as `f`, or an operator `(<+>)` stored as `<+>`.
    Value(String),
    /// An uppercase type or class name with its selected members. A bare
    /// uppercase item never names a data constructor: constructors travel only
    /// through `T(..)` or `T(A)`.
    Entity {
        /// The type or class name.
        name: String,
        /// The constructors or methods that travel with it.
        members: Members,
    },
}

/// One entry of a `module (...)` export list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportItem {
    /// A value, type or class exported by name.
    Item(ImportItem),
    /// `module M`: re-export every entity imported under the alias `M`.
    Module(String),
}

/// Which names an import brings into scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportList {
    /// Every exported name (no item list).
    All,
    /// Only the listed names (`(f, T(..))`); an empty list imports only instances.
    Only(Vec<ImportItem>),
    /// Every exported name except the listed ones (`hiding (f)`).
    Hiding(Vec<ImportItem>),
}

/// A top-level `import [qualified] "path" [as M] [[hiding] (items)];` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportDecl {
    /// The module path exactly as written between the quotes.
    pub path: String,
    /// Whether names are only reachable through the alias (`qualified`).
    pub qualified: bool,
    /// The `as M` alias, if any.
    pub alias: Option<String>,
    /// Which names the import brings into scope.
    pub items: ImportList,
}

/// A top-level declaration. The enum carries `Let`, `Data`, `TypeAlias`,
/// `Class`, `Instance`, `Fixity`, `Module` and `Import` variants; `doc` is a
/// reserved landing pad for
/// Haddock-style attachment and is always `None` this slice.
#[derive(Debug, Clone, PartialEq)]
pub enum Decl {
    /// A top-level `let name [: ty] = value;` binding.
    Let {
        name: String,
        ty_ann: Option<TypeAnnotation>,
        value: Expr,
        /// Reserved landing pad for attached doc text. Always `None` this
        /// slice; populated when Haddock-style attachment lands.
        doc: Option<String>,
    },

    /// A top-level `data Name params = Ctor ... | ... [deriving (C, ...)];`
    /// declaration.
    Data {
        name: String,
        type_params: Vec<String>,
        constructors: Vec<(String, Vec<TypeAnnotation>)>,
        /// Classes named by the `deriving` clause in written order (linked
        /// names after module linking); empty without a clause.
        deriving: Vec<String>,
        /// Reserved landing pad for attached doc text. Always `None` this
        /// slice; populated when Haddock-style attachment lands.
        doc: Option<String>,
    },

    /// A top-level `type Name = TypeExpr;` alias declaration.
    TypeAlias {
        name: String,
        ty_expr: TypeExpr,
        /// Reserved landing pad for attached doc text. Always `None` this
        /// slice; populated when Haddock-style attachment lands.
        doc: Option<String>,
    },

    /// A top-level single-parameter `class Name param where { method : ty; };`
    /// declaration. Typechecked since M2.2b2a; runs through dictionary passing (M2.3).
    Class {
        name: String,
        param: String,
        /// (class, type variable) superclass constraints; always empty until M2.5.
        superclasses: Vec<(String, String)>,
        methods: Vec<(String, TypeAnnotation)>,
        /// Reserved landing pad for attached doc text. Always `None` this
        /// slice; populated when Haddock-style attachment lands.
        doc: Option<String>,
    },

    /// A top-level `instance [ctx =>] Class head where { method = expr; };`
    /// declaration. `context` holds `(class, type variable)` constraints.
    /// The parser accepts any single atomic head and any `(Class, tyvar)`
    /// context; Haskell-98 head-shape validation (`T a1..an` with distinct
    /// variables, or a bare constructor for constructor classes) and context
    /// validation are the M2.2b typechecker's job. Parsed only; the
    /// typechecker rejects it until M2.2b.
    Instance {
        class: String,
        context: Vec<(String, String)>,
        head: TypeAnnotation,
        methods: Vec<(String, Expr)>,
        /// Reserved landing pad for attached doc text. Always `None` this
        /// slice; populated when Haddock-style attachment lands.
        doc: Option<String>,
    },

    /// A top-level fixity declaration such as `infixr 5 ++;` (keywords
    /// `infixl`, `infixr`, `infix`). It applies to the whole file while
    /// parsing; later stages ignore it. Operators named by an identifier
    /// (written in backticks in source) are stored without the backticks.
    Fixity {
        assoc: Assoc,
        prec: u8,
        ops: Vec<String>,
    },

    /// The optional `module (...)` export-list header. It must be the first
    /// declaration; later stages ignore it until the module resolver
    /// interprets it.
    Module {
        /// The exported items, in source order.
        exports: Vec<ExportItem>,
    },

    /// An `import` declaration. Imports come before every other declaration
    /// except the header; the module loader links them away, and the type
    /// checker rejects any import that is still unresolved.
    Import(ImportDecl),
}

/// A whole `ParLang` program: a list of declarations followed by an optional
/// trailing expression. Consumed directly by typecheck, eval, dot, Display,
/// and REPL persistence — there is NO lowering to a nested `Expr`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Program {
    pub decls: Vec<Decl>,
    pub body: Option<Expr>,
    /// Constructors this program's string literals desugar to; see
    /// [`StringNames`].
    pub strings: StringNames,
}

/// The constructor names a string literal desugars to, as resolved in the
/// root module after linking: plain `Cons` and `Nil` unless the linker
/// renamed them. The list type follows from the cons constructor's owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringNames {
    /// Linked name of the cons constructor.
    pub cons: String,
    /// Linked name of the empty-list constructor.
    pub nil: String,
}

impl Default for StringNames {
    fn default() -> Self {
        Self {
            cons: "Cons".to_string(),
            nil: "Nil".to_string(),
        }
    }
}

/// Expression types in the language
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// Integer literal: 42
    Int(i64),

    /// Boolean literal: true, false
    Bool(bool),

    /// Character literal: 'a', 'Z', '\n'
    Char(char),

    /// Floating point literal: 3.14, -2.5, 0.0
    Float(f64),

    /// Variable reference: x, y, foo
    Var(String),

    /// Binary operation: e1 + e2, e1 * e2, etc.
    BinOp(BinOp, Box<Expr>, Box<Expr>),

    /// Prefix negation: `- e`, at the precedence of binary `-` (`infixl 6`).
    Neg(Box<Expr>),

    /// If-then-else: if e1 then e2 else e3
    If(Box<Expr>, Box<Expr>, Box<Expr>),

    /// Let binding: let x = e1 in e2
    /// Optional type annotation for the variable
    Let(String, Option<TypeAnnotation>, Box<Expr>, Box<Expr>),

    /// Function definition: fun x -> e
    /// Optional type annotation for the parameter
    Fun(String, Option<TypeAnnotation>, Box<Expr>),

    /// Function application: f e
    App(Box<Expr>, Box<Expr>),

    /// Recursive function definition: rec name -> body
    /// The function can reference itself by name within its body
    Rec(String, Box<Expr>),

    /// Pattern matching: match e with | p1 -> e1 | p2 -> e2 | ...
    /// (scrutinee expression, vector of (pattern, result expression) arms)
    Match(Box<Expr>, Vec<(Pattern, Expr)>),

    /// Tuple construction: (e1, e2, e3, ...)
    Tuple(Vec<Expr>),

    /// Tuple projection: e.0, e.1, e.2, ...
    TupleProj(Box<Expr>, usize),

    /// Type alias definition: `type Name = TypeExpr in body`
    /// Defines a type alias that can be used in the body expression
    TypeAlias(String, TypeExpr, Box<Expr>),

    /// Record construction: { field1: expr1, field2: expr2, ... }
    /// Vec maintains insertion order for display purposes
    Record(Vec<(String, Expr)>),

    /// Field access: expr.field
    /// Accesses a named field from a record
    FieldAccess(Box<Expr>, String),

    /// Data type definition: data Name a b = Constructor1 T1 T2 | Constructor2 T3 | ...
    /// Payload fields are atomic types; parenthesise applications, e.g. `Cons a (List a)`.
    /// Introduces a new algebraic data type with constructors
    TypeDef {
        /// Type name (e.g., "Option", "Either", "List")
        name: String,
        /// Type parameters (e.g., `["a", "b"]` for polymorphic types)
        type_params: Vec<String>,
        /// Constructors: (name, payload types)
        /// e.g., `[("Some", vec![TypeAnnotation::Var("a")]), ("None", vec![])]`
        constructors: Vec<(String, Vec<TypeAnnotation>)>,
        /// Body expression where this type is in scope
        body: Box<Expr>,
    },

    /// Constructor application: Some 42, Cons 1 rest, Left x
    Constructor(String, Vec<Expr>),
}

/// Binary operators
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add, // +
    Sub, // -
    Mul, // *
    Div, // /
    Eq,  // ==
    Neq, // !=
    Lt,  // <
    Le,  // <=
    Gt,  // >
    Ge,  // >=
}

/// Format a char literal with its escape sequences (extracted from the
/// `Expr` Display impl to keep its line count down).
fn fmt_char_literal(f: &mut fmt::Formatter, c: char) -> fmt::Result {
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

/// Format a `TypeDef` (sum-type declaration) expression (extracted from the
/// `Expr` Display impl to keep its line count down).
fn fmt_type_def(
    f: &mut fmt::Formatter,
    name: &str,
    type_params: &[String],
    constructors: &[(String, Vec<TypeAnnotation>)],
    body: &Expr,
) -> fmt::Result {
    write!(f, "(data {name}")?;
    for param in type_params {
        write!(f, " {param}")?;
    }
    write!(f, " =")?;
    for (i, (ctor, types)) in constructors.iter().enumerate() {
        if i > 0 {
            write!(f, " |")?;
        }
        write!(f, " {ctor}")?;
        for ty in types {
            fmt_payload_field(f, ty)?;
        }
    }
    write!(f, " in {body})")
}

/// Write one constructor payload field or applied-type argument preceded by a
/// space. Applied types are parenthesised so the output re-parses as a single
/// atomic field; function types already print their own parentheses. Used for
/// constructor payloads and for the arguments of `TypeAnnotation::App`.
fn fmt_payload_field(f: &mut fmt::Formatter, ty: &TypeAnnotation) -> fmt::Result {
    match ty {
        TypeAnnotation::App(..) | TypeAnnotation::VarApp(..) => write!(f, " ({ty})"),
        _ => write!(f, " {ty}"),
    }
}

/// Write a non-empty constraint context as `(C a, D b) => `; an empty
/// context writes nothing. Shared by `class` and `instance` Display.
fn fmt_constraint_context(f: &mut fmt::Formatter, context: &[(String, String)]) -> fmt::Result {
    if context.is_empty() {
        return Ok(());
    }
    let constraints: Vec<String> = context
        .iter()
        .map(|(name, var)| format!("{name} {var}"))
        .collect();
    write!(f, "({}) => ", constraints.join(", "))
}

/// Render a fixity declaration without its trailing `;`, for example
/// `infixl 6 <+>`. Operators named by an identifier are written in backticks.
pub fn fixity_decl_text(assoc: Assoc, prec: u8, ops: &[String]) -> String {
    let keyword = match assoc {
        Assoc::Left => "infixl",
        Assoc::Right => "infixr",
        Assoc::NonAssoc => "infix",
    };
    let names: Vec<String> = ops
        .iter()
        .map(|op| {
            if op.starts_with(|c: char| c.is_alphabetic() || c == '_') {
                format!("`{op}`")
            } else {
                op.clone()
            }
        })
        .collect();
    format!("{keyword} {prec} {}", names.join(", "))
}

/// Render a value name in an import or export item: identifiers (also `M.f`)
/// print bare, operators (also `M.++`) in parentheses (`f`, `(<+>)`).
fn value_name_text(name: &str) -> String {
    if name.ends_with(|c: char| c.is_alphanumeric() || c == '_') {
        name.to_string()
    } else {
        format!("({name})")
    }
}

/// Render one import or export item (`f`, `(<+>)`, `T`, `T(..)`, `C(m, (<+>))`).
fn import_item_text(item: &ImportItem) -> String {
    match item {
        ImportItem::Value(name) => value_name_text(name),
        ImportItem::Entity { name, members } => match members {
            Members::NameOnly => name.clone(),
            Members::All => format!("{name}(..)"),
            Members::Listed(names) => {
                let listed: Vec<String> = names
                    .iter()
                    .map(String::as_str)
                    .map(value_name_text)
                    .collect();
                format!("{name}({})", listed.join(", "))
            }
        },
    }
}

/// Render a parenthesised, comma-separated item list such as `(f, T(..))`.
fn import_items_text(items: &[ImportItem]) -> String {
    let rendered: Vec<String> = items.iter().map(import_item_text).collect();
    format!("({})", rendered.join(", "))
}

/// Render a `module (...)` export-list header without its trailing `;`,
/// for example `module (double, (>>=), Tree(..), module L)`.
pub fn module_decl_text(exports: &[ExportItem]) -> String {
    let rendered: Vec<String> = exports
        .iter()
        .map(|export| match export {
            ExportItem::Item(item) => import_item_text(item),
            ExportItem::Module(alias) => format!("module {alias}"),
        })
        .collect();
    format!("module ({})", rendered.join(", "))
}

/// Render an `import` declaration without its trailing `;`, for example
/// `import qualified "std/list.par" as L hiding (map)`.
pub fn import_decl_text(import: &ImportDecl) -> String {
    let mut text = String::from("import ");
    if import.qualified {
        text.push_str("qualified ");
    }
    text.push('"');
    text.push_str(&import.path);
    text.push('"');
    if let Some(alias) = &import.alias {
        text.push_str(" as ");
        text.push_str(alias);
    }
    match &import.items {
        ImportList::All => {}
        ImportList::Only(items) => {
            text.push(' ');
            text.push_str(&import_items_text(items));
        }
        ImportList::Hiding(items) => {
            text.push_str(" hiding ");
            text.push_str(&import_items_text(items));
        }
    }
    text
}

/// Format a `class` declaration (extracted from the `Program` Display impl to
/// keep its line count down). Methods are separated by `;` inside braces.
fn fmt_class_decl(
    f: &mut fmt::Formatter,
    name: &str,
    param: &str,
    superclasses: &[(String, String)],
    methods: &[(String, TypeAnnotation)],
) -> fmt::Result {
    write!(f, "class ")?;
    fmt_constraint_context(f, superclasses)?;
    write!(f, "{name} {param} where {{")?;
    for (i, (method, ty)) in methods.iter().enumerate() {
        if i > 0 {
            write!(f, ";")?;
        }
        write!(f, " {method} : {ty}")?;
    }
    write!(f, " }}")
}

/// Format an `instance` declaration (extracted from the `Program` Display
/// impl). A non-empty context is always parenthesised and an applied head is
/// parenthesised via `fmt_payload_field`.
fn fmt_instance_decl(
    f: &mut fmt::Formatter,
    class: &str,
    context: &[(String, String)],
    head: &TypeAnnotation,
    methods: &[(String, Expr)],
) -> fmt::Result {
    write!(f, "instance ")?;
    fmt_constraint_context(f, context)?;
    write!(f, "{class}")?;
    fmt_payload_field(f, head)?;
    write!(f, " where {{")?;
    for (i, (method, value)) in methods.iter().enumerate() {
        if i > 0 {
            write!(f, ";")?;
        }
        write!(f, " {method} = {value}")?;
    }
    write!(f, " }}")
}

/// Format a record literal (extracted from the `Expr` Display impl to keep
/// its line count down).
fn fmt_record(f: &mut fmt::Formatter, fields: &[(String, Expr)]) -> fmt::Result {
    write!(f, "{{")?;
    for (i, (name, expr)) in fields.iter().enumerate() {
        if i > 0 {
            write!(f, ", ")?;
        }
        write!(f, "{name}: {expr}")?;
    }
    write!(f, "}}")
}

/// Write one constructor-pattern argument preceded by a space. A
/// `Pattern::Constructor` with arguments, a `Pattern::Record` and a negative
/// integer literal are parenthesised so the output re-parses as a single
/// `pattern_atom`; every other pattern is atomic or prints its own delimiters.
fn fmt_pattern_arg(f: &mut fmt::Formatter, arg: &Pattern) -> fmt::Result {
    let needs_parens = match arg {
        Pattern::Constructor(_, args) => !args.is_empty(),
        Pattern::Record(_) => true,
        Pattern::Literal(Literal::Int(n)) => *n < 0,
        _ => false,
    };
    if needs_parens {
        write!(f, " ({arg})")
    } else {
        write!(f, " {arg}")
    }
}

/// Write the base of a `TupleProj` or `FieldAccess`. A constructor applied to
/// arguments and a numeric literal are parenthesised so the trailing `.index`
/// or `.field` binds to the whole base when re-parsed by `proj_expr`.
fn fmt_projection_base(f: &mut fmt::Formatter, base: &Expr) -> fmt::Result {
    let needs_parens = match base {
        Expr::Constructor(_, args) => !args.is_empty(),
        // A negation is never atomic, like a negative literal: `-x.0`
        // re-parses as `- (x.0)`. Merged into one arm (not a separate
        // `Expr::Neg(_)` arm) because clippy's `match_same_arms` denies
        // two arms with an identical `=> true` body.
        Expr::Int(_) | Expr::Float(_) | Expr::Neg(_) => true,
        _ => false,
    };
    if needs_parens {
        write!(f, "({base})")
    } else {
        write!(f, "{base}")
    }
}

/// Write one constructor argument preceded by a space. A constructor applied
/// to arguments and a negative number literal are parenthesised so the output
/// re-parses as a single argument; every other expression is atomic or prints
/// its own delimiters.
fn fmt_constructor_arg(f: &mut fmt::Formatter, arg: &Expr) -> fmt::Result {
    let needs_parens = match arg {
        Expr::Constructor(_, args) => !args.is_empty(),
        Expr::Int(n) => *n < 0,
        Expr::Float(x) => x.is_sign_negative(),
        // A negation is never atomic: `Some -x` re-parses as `Some - x`.
        Expr::Neg(_) => true,
        _ => false,
    };
    if needs_parens {
        write!(f, " ({arg})")
    } else {
        write!(f, " {arg}")
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Expr::Int(n) => write!(f, "{n}"),
            Expr::Bool(b) => write!(f, "{b}"),
            Expr::Char(c) => fmt_char_literal(f, *c),
            Expr::Float(fl) => write!(f, "{fl}"),
            Expr::Var(name) => write!(f, "{name}"),
            Expr::BinOp(op, left, right) => write!(f, "({left} {op} {right})"),
            Expr::Neg(inner) => write!(f, "(- {inner})"),
            Expr::If(cond, then_branch, else_branch) => {
                write!(f, "(if {cond} then {then_branch} else {else_branch})")
            }
            Expr::Let(name, ty_ann, value, body) => {
                if let Some(ty) = ty_ann {
                    write!(f, "(let {name} : {ty} = {value} in {body})")
                } else {
                    write!(f, "(let {name} = {value} in {body})")
                }
            }
            Expr::Fun(param, ty_ann, body) => {
                if let Some(ty) = ty_ann {
                    write!(f, "(fun ({param} : {ty}) -> {body})")
                } else {
                    write!(f, "(fun {param} -> {body})")
                }
            }
            Expr::App(func, arg) => write!(f, "({func} {arg})"),
            Expr::Rec(name, body) => write!(f, "(rec {name} -> {body})"),
            Expr::Match(scrutinee, arms) => {
                write!(f, "(match {scrutinee} with")?;
                for (pattern, result) in arms {
                    write!(f, " | {pattern} -> {result}")?;
                }
                write!(f, ")")
            }
            Expr::Tuple(elements) => {
                write!(f, "(")?;
                for (i, elem) in elements.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{elem}")?;
                }
                write!(f, ")")
            }
            Expr::TupleProj(tuple, index) => {
                fmt_projection_base(f, tuple)?;
                write!(f, ".{index}")
            }
            Expr::TypeAlias(name, ty_expr, body) => {
                write!(f, "(type {name} = {ty_expr} in {body})")
            }
            Expr::Record(fields) => fmt_record(f, fields),
            Expr::FieldAccess(record, field) => {
                fmt_projection_base(f, record)?;
                write!(f, ".{field}")
            }
            Expr::TypeDef {
                name,
                type_params,
                constructors,
                body,
            } => fmt_type_def(f, name, type_params, constructors, body),
            Expr::Constructor(name, args) => {
                write!(f, "{name}")?;
                for arg in args {
                    fmt_constructor_arg(f, arg)?;
                }
                Ok(())
            }
        }
    }
}

impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.decls.is_empty() {
            return match &self.body {
                Some(body) => write!(f, "{body}"),
                None => Ok(()),
            };
        }

        write!(f, "(")?;
        for (index, decl) in self.decls.iter().enumerate() {
            if index > 0 {
                write!(f, "; ")?;
            }
            match decl {
                Decl::Let {
                    name,
                    ty_ann,
                    value,
                    ..
                } => {
                    if let Some(ty) = ty_ann {
                        write!(f, "let {name} : {ty} = {value}")?;
                    } else {
                        write!(f, "let {name} = {value}")?;
                    }
                }
                Decl::Data {
                    name,
                    type_params,
                    constructors,
                    deriving,
                    ..
                } => {
                    write!(f, "data {name}")?;
                    for param in type_params {
                        write!(f, " {param}")?;
                    }
                    write!(f, " =")?;
                    for (i, (ctor, types)) in constructors.iter().enumerate() {
                        if i > 0 {
                            write!(f, " |")?;
                        }
                        write!(f, " {ctor}")?;
                        for ty in types {
                            fmt_payload_field(f, ty)?;
                        }
                    }
                    if !deriving.is_empty() {
                        write!(f, " deriving ({})", deriving.join(", "))?;
                    }
                }
                Decl::TypeAlias { name, ty_expr, .. } => {
                    write!(f, "type {name} = {ty_expr}")?;
                }
                Decl::Class {
                    name,
                    param,
                    superclasses,
                    methods,
                    ..
                } => fmt_class_decl(f, name, param, superclasses, methods)?,
                Decl::Instance {
                    class,
                    context,
                    head,
                    methods,
                    ..
                } => fmt_instance_decl(f, class, context, head, methods)?,
                Decl::Fixity { assoc, prec, ops } => {
                    f.write_str(&fixity_decl_text(*assoc, *prec, ops))?;
                }
                Decl::Module { exports } => {
                    f.write_str(&module_decl_text(exports))?;
                }
                Decl::Import(import) => {
                    f.write_str(&import_decl_text(import))?;
                }
            }
        }
        if let Some(body) = &self.body {
            write!(f, "; {body}")?;
        }
        write!(f, ")")
    }
}

impl fmt::Display for TypeExpr {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            TypeExpr::Int => write!(f, "Int"),
            TypeExpr::Bool => write!(f, "Bool"),
            TypeExpr::Fun(arg, ret) => {
                // Add parentheses around function arguments if they are also functions
                match arg.as_ref() {
                    TypeExpr::Fun(_, _) => write!(f, "({arg}) -> {ret}"),
                    _ => write!(f, "{arg} -> {ret}"),
                }
            }
            TypeExpr::Alias(name) => write!(f, "{name}"),
        }
    }
}

impl fmt::Display for TypeAnnotation {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            TypeAnnotation::Concrete(name) | TypeAnnotation::Var(name) => write!(f, "{name}"),
            TypeAnnotation::Fun(arg, ret) => write!(f, "({arg} -> {ret})"),
            TypeAnnotation::App(name, args) | TypeAnnotation::VarApp(name, args) => {
                write!(f, "{name}")?;
                for arg in args {
                    fmt_payload_field(f, arg)?;
                }
                Ok(())
            }
        }
    }
}

impl fmt::Display for Literal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Literal::Int(n) => write!(f, "{n}"),
            Literal::Bool(b) => write!(f, "{b}"),
            Literal::Char(c) => {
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
        }
    }
}

impl fmt::Display for Pattern {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Pattern::Literal(lit) => write!(f, "{lit}"),
            Pattern::Var(name) => write!(f, "{name}"),
            Pattern::Wildcard => write!(f, "_"),
            Pattern::Tuple(patterns) => {
                write!(f, "(")?;
                for (i, pat) in patterns.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{pat}")?;
                }
                write!(f, ")")
            }
            Pattern::Record(fields) => {
                write!(f, "{{")?;
                for (i, (name, pattern)) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{name}: {pattern}")?;
                }
                write!(f, "}}")
            }
            Pattern::Constructor(name, patterns) => {
                write!(f, "{name}")?;
                for pattern in patterns {
                    fmt_pattern_arg(f, pattern)?;
                }
                Ok(())
            }
        }
    }
}

impl fmt::Display for BinOp {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let s = match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Eq => "==",
            BinOp::Neq => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
        };
        write!(f, "{s}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixity_decl_display() {
        let program = Program {
            decls: vec![Decl::Fixity {
                assoc: crate::fixity::Assoc::Right,
                prec: 5,
                ops: vec!["++".to_string(), "div".to_string()],
            }],
            body: Some(Expr::Int(1)),
            ..Program::default()
        };
        assert_eq!(program.to_string(), "(infixr 5 ++, `div`; 1)");
        let text = fixity_decl_text(crate::fixity::Assoc::NonAssoc, 4, &["<=>".to_string()]);
        assert_eq!(text, "infix 4 <=>");
    }

    #[test]
    fn module_and_import_decl_display() {
        let exports = vec![
            ExportItem::Item(ImportItem::Value("double".to_string())),
            ExportItem::Item(ImportItem::Value(">>=".to_string())),
            ExportItem::Item(ImportItem::Entity {
                name: "Tree".to_string(),
                members: Members::All,
            }),
            ExportItem::Item(ImportItem::Entity {
                name: "Shape".to_string(),
                members: Members::NameOnly,
            }),
            ExportItem::Item(ImportItem::Entity {
                name: "Eq".to_string(),
                members: Members::Listed(vec!["eq".to_string(), "<+>".to_string()]),
            }),
            ExportItem::Module("L".to_string()),
        ];
        assert_eq!(
            module_decl_text(&exports),
            "module (double, (>>=), Tree(..), Shape, Eq(eq, (<+>)), module L)"
        );
        assert_eq!(module_decl_text(&[]), "module ()");

        let plain = ImportDecl {
            path: "lib.par".to_string(),
            qualified: false,
            alias: None,
            items: ImportList::All,
        };
        assert_eq!(import_decl_text(&plain), "import \"lib.par\"");

        let hiding = ImportDecl {
            path: "std/list.par".to_string(),
            qualified: true,
            alias: Some("L".to_string()),
            items: ImportList::Hiding(vec![
                ImportItem::Value("map".to_string()),
                ImportItem::Value("++".to_string()),
            ]),
        };
        assert_eq!(
            import_decl_text(&hiding),
            "import qualified \"std/list.par\" as L hiding (map, (++))"
        );

        let only = ImportDecl {
            path: "p".to_string(),
            qualified: false,
            alias: None,
            items: ImportList::Only(vec![
                ImportItem::Value("f".to_string()),
                ImportItem::Entity {
                    name: "T".to_string(),
                    members: Members::All,
                },
            ]),
        };
        assert_eq!(import_decl_text(&only), "import \"p\" (f, T(..))");

        let empty = ImportDecl {
            path: "p".to_string(),
            qualified: false,
            alias: None,
            items: ImportList::Only(Vec::new()),
        };
        assert_eq!(import_decl_text(&empty), "import \"p\" ()");

        let aliased = ImportDecl {
            path: "p".to_string(),
            qualified: false,
            alias: Some("M".to_string()),
            items: ImportList::All,
        };
        assert_eq!(import_decl_text(&aliased), "import \"p\" as M");

        let program = Program {
            decls: vec![
                Decl::Module {
                    exports: vec![ExportItem::Item(ImportItem::Value("f".to_string()))],
                },
                Decl::Import(plain),
            ],
            body: Some(Expr::Int(1)),
            ..Program::default()
        };
        assert_eq!(program.to_string(), "(module (f); import \"lib.par\"; 1)");
    }

    // Test Expr variants construction and equality
    #[test]
    fn test_expr_int() {
        let expr = Expr::Int(42);
        assert_eq!(expr, Expr::Int(42));
        assert_ne!(expr, Expr::Int(43));
    }

    #[test]
    fn test_expr_bool() {
        let expr_true = Expr::Bool(true);
        let expr_false = Expr::Bool(false);
        assert_eq!(expr_true, Expr::Bool(true));
        assert_eq!(expr_false, Expr::Bool(false));
        assert_ne!(expr_true, expr_false);
    }

    #[test]
    fn test_expr_var() {
        let expr = Expr::Var("x".to_string());
        assert_eq!(expr, Expr::Var("x".to_string()));
        assert_ne!(expr, Expr::Var("y".to_string()));
    }

    #[test]
    fn test_expr_binop() {
        let expr = Expr::BinOp(BinOp::Add, Box::new(Expr::Int(1)), Box::new(Expr::Int(2)));
        let expr2 = Expr::BinOp(BinOp::Add, Box::new(Expr::Int(1)), Box::new(Expr::Int(2)));
        assert_eq!(expr, expr2);
    }

    #[test]
    fn test_expr_if() {
        let expr = Expr::If(
            Box::new(Expr::Bool(true)),
            Box::new(Expr::Int(1)),
            Box::new(Expr::Int(2)),
        );
        assert_eq!(
            expr,
            Expr::If(
                Box::new(Expr::Bool(true)),
                Box::new(Expr::Int(1)),
                Box::new(Expr::Int(2)),
            )
        );
    }

    #[test]
    fn test_expr_let() {
        let expr = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(42)),
            Box::new(Expr::Var("x".to_string())),
        );
        assert_eq!(
            expr,
            Expr::Let(
                "x".to_string(),
                None,
                Box::new(Expr::Int(42)),
                Box::new(Expr::Var("x".to_string())),
            )
        );
    }

    #[test]
    fn test_expr_fun() {
        let expr = Expr::Fun("x".to_string(), None, Box::new(Expr::Var("x".to_string())));
        assert_eq!(
            expr,
            Expr::Fun("x".to_string(), None, Box::new(Expr::Var("x".to_string())))
        );
    }

    #[test]
    fn test_expr_app() {
        let expr = Expr::App(
            Box::new(Expr::Var("f".to_string())),
            Box::new(Expr::Int(42)),
        );
        assert_eq!(
            expr,
            Expr::App(
                Box::new(Expr::Var("f".to_string())),
                Box::new(Expr::Int(42)),
            )
        );
    }

    #[test]
    fn test_program() {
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
        assert_eq!(program, program.clone());
    }

    #[test]
    fn string_names_default_to_the_plain_list_constructors() {
        let names = StringNames::default();
        assert_eq!((names.cons.as_str(), names.nil.as_str()), ("Cons", "Nil"));
        let parsed = crate::parser::parse_program("\"ab\"").unwrap();
        assert_eq!(parsed.strings, names);
        assert_eq!(Program::default().strings, names);
    }

    // Test Clone trait
    #[test]
    fn test_expr_clone() {
        let expr = Expr::Int(42);
        let cloned = expr.clone();
        assert_eq!(expr, cloned);
    }

    #[test]
    fn test_binop_clone() {
        let op = BinOp::Add;
        let cloned = op;
        assert_eq!(op, cloned);
    }

    #[test]
    fn test_display_constructor_parenthesises_compound_args() {
        let some = |arg: Expr| Expr::Constructor("Some".to_string(), vec![arg]);
        assert_eq!(some(some(Expr::Int(1))).to_string(), "Some (Some 1)");
        assert_eq!(some(Expr::Int(-1)).to_string(), "Some (-1)");
        assert_eq!(some(Expr::Float(-2.5)).to_string(), "Some (-2.5)");
        let none = Expr::Constructor("None".to_string(), vec![]);
        assert_eq!(some(none).to_string(), "Some None");
        assert_eq!(some(Expr::Var("x".to_string())).to_string(), "Some x");
    }

    #[test]
    fn test_display_pattern_parenthesises_compound_args() {
        let ctor = |name: &str, args: Vec<Pattern>| Pattern::Constructor(name.to_string(), args);
        let var = |name: &str| Pattern::Var(name.to_string());
        let nested = ctor(
            "Cons",
            vec![var("x"), ctor("Cons", vec![var("y"), ctor("Nil", vec![])])],
        );
        assert_eq!(nested.to_string(), "Cons x (Cons y Nil)");
        let negative = ctor("Some", vec![Pattern::Literal(Literal::Int(-1))]);
        assert_eq!(negative.to_string(), "Some (-1)");
        let record = ctor(
            "Some",
            vec![Pattern::Record(vec![("x".to_string(), var("a"))])],
        );
        assert_eq!(record.to_string(), "Some ({x: a})");
        let nullary = ctor("Cons", vec![var("x"), ctor("Nil", vec![])]);
        assert_eq!(nullary.to_string(), "Cons x Nil");
        let tuple = ctor("Some", vec![Pattern::Tuple(vec![var("a"), var("b")])]);
        assert_eq!(tuple.to_string(), "Some (a, b)");
    }

    #[test]
    fn test_display_pattern_round_trips_through_the_parser() {
        let sources = [
            "match v with | Cons x (Cons y Nil) -> 0",
            "match v with | Cons (-1) xs -> 0",
            "match v with | Cons -1 xs -> 0",
            "match v with | Some ({x: a}) -> 0",
            "match v with | Pair (Some a) (Some (Some b)) -> 0",
        ];
        for source in sources {
            let parsed = crate::parser::parse_expr(source).expect("pattern source parses");
            let reparsed =
                crate::parser::parse_expr(&parsed.to_string()).expect("display output parses");
            assert_eq!(reparsed, parsed);
        }
    }

    #[test]
    fn test_display_projection_parenthesises_compound_base() {
        let some_r = Expr::Constructor("Some".to_string(), vec![Expr::Var("r".to_string())]);
        let access = Expr::FieldAccess(Box::new(some_r.clone()), "name".to_string());
        assert_eq!(access.to_string(), "(Some r).name");
        let proj = Expr::TupleProj(Box::new(some_r), 0);
        assert_eq!(proj.to_string(), "(Some r).0");
        let literal = Expr::TupleProj(Box::new(Expr::Int(1)), 0);
        assert_eq!(literal.to_string(), "(1).0");
        let plain = Expr::FieldAccess(Box::new(Expr::Var("r".to_string())), "name".to_string());
        assert_eq!(plain.to_string(), "r.name");
    }

    #[test]
    fn test_display_parenthesises_negation_in_argument_and_base() {
        let neg_x = Expr::Neg(Box::new(Expr::Var("x".to_string())));
        let some = Expr::Constructor("Some".to_string(), vec![neg_x.clone()]);
        assert_eq!(some.to_string(), "Some ((- x))");
        let proj = Expr::TupleProj(Box::new(neg_x), 0);
        assert_eq!(proj.to_string(), "((- x)).0");
    }

    #[test]
    fn test_display_negation_round_trips_through_the_parser() {
        let neg_x = Expr::Neg(Box::new(Expr::Var("x".to_string())));
        let some = Expr::Constructor("Some".to_string(), vec![neg_x.clone()]);
        let proj = Expr::TupleProj(Box::new(neg_x.clone()), 0);
        let inner_proj = Expr::TupleProj(Box::new(Expr::Var("x".to_string())), 0);
        let negated_proj = Expr::Neg(Box::new(inner_proj));
        for expr in [neg_x, some, proj, negated_proj] {
            let printed = expr.to_string();
            let reparsed = crate::parser::parse_expr(&printed).expect("display output parses");
            assert_eq!(reparsed, expr, "{printed}");
        }
    }

    #[test]
    fn test_display_projection_round_trips_through_the_parser() {
        let sources = ["(Some r).name", "(Some r).0", "(f x).0", "r.name"];
        for source in sources {
            let parsed = crate::parser::parse_expr(source).expect("projection source parses");
            assert_eq!(parsed.to_string(), source);
            let reparsed =
                crate::parser::parse_expr(&parsed.to_string()).expect("display output parses");
            assert_eq!(reparsed, parsed);
        }
    }

    #[test]
    fn test_display_constructor_round_trips_through_the_parser() {
        let sources = [
            "Some (Some 1)",
            "Cons 'a' (Cons 'b' Nil)",
            "Pair (Some 1) (Some (Some 2))",
        ];
        for source in sources {
            let parsed = crate::parser::parse_expr(source).expect("constructor source parses");
            assert_eq!(parsed.to_string(), source);
            let reparsed =
                crate::parser::parse_expr(&parsed.to_string()).expect("display output parses");
            assert_eq!(reparsed, parsed);
        }
    }

    // Test Display implementation for Expr
    #[test]
    fn test_display_int() {
        assert_eq!(format!("{}", Expr::Int(42)), "42");
        assert_eq!(format!("{}", Expr::Int(-10)), "-10");
    }

    #[test]
    fn test_display_bool() {
        assert_eq!(format!("{}", Expr::Bool(true)), "true");
        assert_eq!(format!("{}", Expr::Bool(false)), "false");
    }

    #[test]
    fn test_display_var() {
        assert_eq!(format!("{}", Expr::Var("x".to_string())), "x");
        assert_eq!(format!("{}", Expr::Var("foo_bar".to_string())), "foo_bar");
    }

    #[test]
    fn test_display_binop() {
        let expr = Expr::BinOp(BinOp::Add, Box::new(Expr::Int(1)), Box::new(Expr::Int(2)));
        assert_eq!(format!("{expr}"), "(1 + 2)");
    }

    #[test]
    fn test_display_binop_nested() {
        let expr = Expr::BinOp(
            BinOp::Mul,
            Box::new(Expr::BinOp(
                BinOp::Add,
                Box::new(Expr::Int(1)),
                Box::new(Expr::Int(2)),
            )),
            Box::new(Expr::Int(3)),
        );
        assert_eq!(format!("{expr}"), "((1 + 2) * 3)");
    }

    #[test]
    fn test_display_if() {
        let expr = Expr::If(
            Box::new(Expr::Bool(true)),
            Box::new(Expr::Int(1)),
            Box::new(Expr::Int(2)),
        );
        assert_eq!(format!("{expr}"), "(if true then 1 else 2)");
    }

    #[test]
    fn test_display_let() {
        let expr = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(42)),
            Box::new(Expr::Var("x".to_string())),
        );
        assert_eq!(format!("{expr}"), "(let x = 42 in x)");
    }

    #[test]
    fn test_display_fun() {
        let expr = Expr::Fun("x".to_string(), None, Box::new(Expr::Var("x".to_string())));
        assert_eq!(format!("{expr}"), "(fun x -> x)");
    }

    #[test]
    fn test_display_app() {
        let expr = Expr::App(
            Box::new(Expr::Var("f".to_string())),
            Box::new(Expr::Int(42)),
        );
        assert_eq!(format!("{expr}"), "(f 42)");
    }

    #[test]
    fn test_display_program() {
        let program = Program {
            decls: vec![
                Decl::Let {
                    name: "x".to_string(),
                    ty_ann: None,
                    value: Expr::Int(42),
                    doc: None,
                },
                Decl::Let {
                    name: "y".to_string(),
                    ty_ann: None,
                    value: Expr::Int(10),
                    doc: None,
                },
            ],
            body: Some(Expr::Var("x".to_string())),
            ..Program::default()
        };
        assert_eq!(format!("{program}"), "(let x = 42; let y = 10; x)");
    }

    // Test Display implementation for BinOp
    #[test]
    fn test_binop_display_add() {
        assert_eq!(format!("{}", BinOp::Add), "+");
    }

    #[test]
    fn test_binop_display_sub() {
        assert_eq!(format!("{}", BinOp::Sub), "-");
    }

    #[test]
    fn test_binop_display_mul() {
        assert_eq!(format!("{}", BinOp::Mul), "*");
    }

    #[test]
    fn test_binop_display_div() {
        assert_eq!(format!("{}", BinOp::Div), "/");
    }

    #[test]
    fn test_binop_display_eq() {
        assert_eq!(format!("{}", BinOp::Eq), "==");
    }

    #[test]
    fn test_binop_display_neq() {
        assert_eq!(format!("{}", BinOp::Neq), "!=");
    }

    #[test]
    fn test_binop_display_lt() {
        assert_eq!(format!("{}", BinOp::Lt), "<");
    }

    #[test]
    fn test_binop_display_le() {
        assert_eq!(format!("{}", BinOp::Le), "<=");
    }

    #[test]
    fn test_binop_display_gt() {
        assert_eq!(format!("{}", BinOp::Gt), ">");
    }

    #[test]
    fn test_binop_display_ge() {
        assert_eq!(format!("{}", BinOp::Ge), ">=");
    }

    // Test BinOp equality
    #[test]
    fn test_binop_equality() {
        assert_eq!(BinOp::Add, BinOp::Add);
        assert_ne!(BinOp::Add, BinOp::Sub);
        assert_eq!(BinOp::Eq, BinOp::Eq);
        assert_ne!(BinOp::Lt, BinOp::Gt);
    }

    // Test complex nested expressions
    #[test]
    fn test_complex_nested_expr() {
        // let f = fun x -> x + 1 in f 41
        let expr = Expr::Let(
            "f".to_string(),
            None,
            Box::new(Expr::Fun(
                "x".to_string(),
                None,
                Box::new(Expr::BinOp(
                    BinOp::Add,
                    Box::new(Expr::Var("x".to_string())),
                    Box::new(Expr::Int(1)),
                )),
            )),
            Box::new(Expr::App(
                Box::new(Expr::Var("f".to_string())),
                Box::new(Expr::Int(41)),
            )),
        );
        assert_eq!(format!("{expr}"), "(let f = (fun x -> (x + 1)) in (f 41))");
    }

    #[test]
    fn test_expr_rec() {
        let expr = Expr::Rec("f".to_string(), Box::new(Expr::Var("f".to_string())));
        assert_eq!(
            expr,
            Expr::Rec("f".to_string(), Box::new(Expr::Var("f".to_string())))
        );
    }

    #[test]
    fn test_display_rec() {
        let expr = Expr::Rec(
            "factorial".to_string(),
            Box::new(Expr::Fun(
                "n".to_string(),
                None,
                Box::new(Expr::Var("n".to_string())),
            )),
        );
        assert_eq!(format!("{expr}"), "(rec factorial -> (fun n -> n))");
    }

    // Test Literal construction and equality
    #[test]
    fn test_literal_int() {
        let lit = Literal::Int(42);
        assert_eq!(lit, Literal::Int(42));
        assert_ne!(lit, Literal::Int(43));
    }

    #[test]
    fn test_literal_bool() {
        let lit_true = Literal::Bool(true);
        let lit_false = Literal::Bool(false);
        assert_eq!(lit_true, Literal::Bool(true));
        assert_eq!(lit_false, Literal::Bool(false));
        assert_ne!(lit_true, lit_false);
    }

    // Test Pattern construction and equality
    #[test]
    fn test_pattern_literal() {
        let pat = Pattern::Literal(Literal::Int(42));
        assert_eq!(pat, Pattern::Literal(Literal::Int(42)));
    }

    #[test]
    fn test_pattern_var() {
        let pat = Pattern::Var("x".to_string());
        assert_eq!(pat, Pattern::Var("x".to_string()));
        assert_ne!(pat, Pattern::Var("y".to_string()));
    }

    #[test]
    fn test_pattern_wildcard() {
        let pat = Pattern::Wildcard;
        assert_eq!(pat, Pattern::Wildcard);
    }

    // Test Display for Literal
    #[test]
    fn test_display_literal_int() {
        assert_eq!(format!("{}", Literal::Int(42)), "42");
        assert_eq!(format!("{}", Literal::Int(-10)), "-10");
    }

    #[test]
    fn test_display_literal_bool() {
        assert_eq!(format!("{}", Literal::Bool(true)), "true");
        assert_eq!(format!("{}", Literal::Bool(false)), "false");
    }

    // Test Display for Pattern
    #[test]
    fn test_display_pattern_literal() {
        let pat = Pattern::Literal(Literal::Int(42));
        assert_eq!(format!("{pat}"), "42");
    }

    #[test]
    fn test_display_pattern_var() {
        let pat = Pattern::Var("x".to_string());
        assert_eq!(format!("{pat}"), "x");
    }

    #[test]
    fn test_display_pattern_wildcard() {
        let pat = Pattern::Wildcard;
        assert_eq!(format!("{pat}"), "_");
    }

    // Test Tuple pattern
    #[test]
    fn test_pattern_tuple() {
        let pat = Pattern::Tuple(vec![
            Pattern::Literal(Literal::Int(1)),
            Pattern::Var("x".to_string()),
        ]);
        assert_eq!(
            pat,
            Pattern::Tuple(vec![
                Pattern::Literal(Literal::Int(1)),
                Pattern::Var("x".to_string()),
            ])
        );
    }

    #[test]
    fn test_display_pattern_tuple() {
        let pat = Pattern::Tuple(vec![
            Pattern::Literal(Literal::Int(1)),
            Pattern::Var("x".to_string()),
            Pattern::Wildcard,
        ]);
        assert_eq!(format!("{pat}"), "(1, x, _)");
    }

    #[test]
    fn test_display_pattern_tuple_empty() {
        let pat = Pattern::Tuple(vec![]);
        assert_eq!(format!("{pat}"), "()");
    }

    #[test]
    fn test_display_pattern_tuple_nested() {
        let pat = Pattern::Tuple(vec![
            Pattern::Tuple(vec![
                Pattern::Var("x".to_string()),
                Pattern::Var("y".to_string()),
            ]),
            Pattern::Var("z".to_string()),
        ]);
        assert_eq!(format!("{pat}"), "((x, y), z)");
    }

    // Test Match expression
    #[test]
    fn test_expr_match() {
        let arms = vec![
            (Pattern::Literal(Literal::Int(0)), Expr::Int(1)),
            (Pattern::Var("n".to_string()), Expr::Var("n".to_string())),
        ];
        let expr = Expr::Match(Box::new(Expr::Var("x".to_string())), arms.clone());
        assert_eq!(
            expr,
            Expr::Match(Box::new(Expr::Var("x".to_string())), arms)
        );
    }

    #[test]
    fn test_display_match() {
        let arms = vec![
            (Pattern::Literal(Literal::Int(0)), Expr::Int(1)),
            (Pattern::Var("n".to_string()), Expr::Var("n".to_string())),
            (Pattern::Wildcard, Expr::Int(42)),
        ];
        let expr = Expr::Match(Box::new(Expr::Var("x".to_string())), arms);
        assert_eq!(
            format!("{expr}"),
            "(match x with | 0 -> 1 | n -> n | _ -> 42)"
        );
    }

    // Test Tuple expression
    #[test]
    fn test_expr_tuple() {
        let expr = Expr::Tuple(vec![Expr::Int(1), Expr::Int(2), Expr::Int(3)]);
        assert_eq!(
            expr,
            Expr::Tuple(vec![Expr::Int(1), Expr::Int(2), Expr::Int(3)])
        );
    }

    #[test]
    fn test_expr_tuple_empty() {
        let expr = Expr::Tuple(vec![]);
        assert_eq!(expr, Expr::Tuple(vec![]));
    }

    #[test]
    fn test_expr_tuple_nested() {
        let expr = Expr::Tuple(vec![
            Expr::Tuple(vec![Expr::Int(1), Expr::Int(2)]),
            Expr::Int(3),
        ]);
        assert_eq!(
            expr,
            Expr::Tuple(vec![
                Expr::Tuple(vec![Expr::Int(1), Expr::Int(2)]),
                Expr::Int(3),
            ])
        );
    }

    #[test]
    fn test_display_tuple() {
        let expr = Expr::Tuple(vec![Expr::Int(1), Expr::Int(2), Expr::Int(3)]);
        assert_eq!(format!("{expr}"), "(1, 2, 3)");
    }

    #[test]
    fn test_display_tuple_empty() {
        let expr = Expr::Tuple(vec![]);
        assert_eq!(format!("{expr}"), "()");
    }

    #[test]
    fn test_display_tuple_single() {
        let expr = Expr::Tuple(vec![Expr::Int(42)]);
        assert_eq!(format!("{expr}"), "(42)");
    }

    #[test]
    fn test_display_tuple_nested() {
        let expr = Expr::Tuple(vec![
            Expr::Tuple(vec![Expr::Int(1), Expr::Int(2)]),
            Expr::Tuple(vec![Expr::Int(3), Expr::Int(4)]),
        ]);
        assert_eq!(format!("{expr}"), "((1, 2), (3, 4))");
    }

    #[test]
    fn test_display_tuple_mixed() {
        let expr = Expr::Tuple(vec![
            Expr::Int(42),
            Expr::Bool(true),
            Expr::Var("x".to_string()),
        ]);
        assert_eq!(format!("{expr}"), "(42, true, x)");
    }

    // Test TupleProj expression
    #[test]
    fn test_expr_tuple_proj() {
        let expr = Expr::TupleProj(Box::new(Expr::Var("t".to_string())), 0);
        assert_eq!(
            expr,
            Expr::TupleProj(Box::new(Expr::Var("t".to_string())), 0)
        );
    }

    #[test]
    fn test_expr_tuple_proj_nested() {
        // t.0.1
        let expr = Expr::TupleProj(
            Box::new(Expr::TupleProj(Box::new(Expr::Var("t".to_string())), 0)),
            1,
        );
        assert_eq!(
            expr,
            Expr::TupleProj(
                Box::new(Expr::TupleProj(Box::new(Expr::Var("t".to_string())), 0)),
                1,
            )
        );
    }

    #[test]
    fn test_display_tuple_proj() {
        let expr = Expr::TupleProj(Box::new(Expr::Var("t".to_string())), 0);
        assert_eq!(format!("{expr}"), "t.0");
    }

    #[test]
    fn test_display_tuple_proj_index() {
        let expr = Expr::TupleProj(Box::new(Expr::Var("pair".to_string())), 1);
        assert_eq!(format!("{expr}"), "pair.1");
    }

    #[test]
    fn test_display_tuple_proj_nested() {
        // ((1, 2), 3).0.1
        let expr = Expr::TupleProj(
            Box::new(Expr::TupleProj(
                Box::new(Expr::Tuple(vec![
                    Expr::Tuple(vec![Expr::Int(1), Expr::Int(2)]),
                    Expr::Int(3),
                ])),
                0,
            )),
            1,
        );
        assert_eq!(format!("{expr}"), "((1, 2), 3).0.1");
    }

    // Test TypeExpr construction and equality
    #[test]
    fn test_type_expr_int() {
        let ty = TypeExpr::Int;
        assert_eq!(ty, TypeExpr::Int);
    }

    #[test]
    fn test_type_expr_bool() {
        let ty = TypeExpr::Bool;
        assert_eq!(ty, TypeExpr::Bool);
    }

    #[test]
    fn test_type_expr_fun() {
        let ty = TypeExpr::Fun(Box::new(TypeExpr::Int), Box::new(TypeExpr::Bool));
        assert_eq!(
            ty,
            TypeExpr::Fun(Box::new(TypeExpr::Int), Box::new(TypeExpr::Bool))
        );
    }

    #[test]
    fn test_type_expr_alias() {
        let ty = TypeExpr::Alias("MyType".to_string());
        assert_eq!(ty, TypeExpr::Alias("MyType".to_string()));
    }

    // Test TypeExpr Display
    #[test]
    fn test_display_type_expr_int() {
        assert_eq!(format!("{}", TypeExpr::Int), "Int");
    }

    #[test]
    fn test_display_type_expr_bool() {
        assert_eq!(format!("{}", TypeExpr::Bool), "Bool");
    }

    #[test]
    fn test_display_type_expr_simple_fun() {
        let ty = TypeExpr::Fun(Box::new(TypeExpr::Int), Box::new(TypeExpr::Bool));
        assert_eq!(format!("{ty}"), "Int -> Bool");
    }

    #[test]
    fn test_display_type_expr_fun_with_fun_arg() {
        // (Int -> Bool) -> Bool
        let ty = TypeExpr::Fun(
            Box::new(TypeExpr::Fun(
                Box::new(TypeExpr::Int),
                Box::new(TypeExpr::Bool),
            )),
            Box::new(TypeExpr::Bool),
        );
        assert_eq!(format!("{ty}"), "(Int -> Bool) -> Bool");
    }

    #[test]
    fn test_display_type_expr_alias() {
        let ty = TypeExpr::Alias("MyFunc".to_string());
        assert_eq!(format!("{ty}"), "MyFunc");
    }

    // Test TypeAlias expression
    #[test]
    fn test_expr_type_alias() {
        let expr = Expr::TypeAlias(
            "MyInt".to_string(),
            TypeExpr::Int,
            Box::new(Expr::Var("x".to_string())),
        );
        assert_eq!(
            expr,
            Expr::TypeAlias(
                "MyInt".to_string(),
                TypeExpr::Int,
                Box::new(Expr::Var("x".to_string())),
            )
        );
    }

    #[test]
    fn test_display_type_alias() {
        let expr = Expr::TypeAlias(
            "MyFunc".to_string(),
            TypeExpr::Fun(Box::new(TypeExpr::Int), Box::new(TypeExpr::Int)),
            Box::new(Expr::Int(42)),
        );
        assert_eq!(format!("{expr}"), "(type MyFunc = Int -> Int in 42)");
    }

    #[test]
    fn test_type_alias_clone() {
        let expr = Expr::TypeAlias("MyInt".to_string(), TypeExpr::Int, Box::new(Expr::Int(42)));
        let cloned = expr.clone();
        assert_eq!(expr, cloned);
    }

    // Test Record expression
    #[test]
    fn test_expr_record_empty() {
        let expr = Expr::Record(vec![]);
        assert_eq!(expr, Expr::Record(vec![]));
    }

    #[test]
    fn test_expr_record_single_field() {
        let expr = Expr::Record(vec![("name".to_string(), Expr::Int(42))]);
        assert_eq!(
            expr,
            Expr::Record(vec![("name".to_string(), Expr::Int(42))])
        );
    }

    #[test]
    fn test_expr_record_multiple_fields() {
        let fields = vec![
            ("name".to_string(), Expr::Int(42)),
            ("age".to_string(), Expr::Int(30)),
        ];
        let expr = Expr::Record(fields.clone());
        assert_eq!(expr, Expr::Record(fields));
    }

    #[test]
    fn test_expr_record_nested() {
        let inner_record = Expr::Record(vec![("x".to_string(), Expr::Int(10))]);
        let outer_record = Expr::Record(vec![
            ("inner".to_string(), inner_record.clone()),
            ("y".to_string(), Expr::Int(20)),
        ]);
        assert_eq!(
            outer_record,
            Expr::Record(vec![
                ("inner".to_string(), inner_record),
                ("y".to_string(), Expr::Int(20)),
            ])
        );
    }

    #[test]
    fn test_display_record_empty() {
        let expr = Expr::Record(vec![]);
        assert_eq!(format!("{expr}"), "{}");
    }

    #[test]
    fn test_display_record_single_field() {
        let expr = Expr::Record(vec![("name".to_string(), Expr::Int(42))]);
        assert_eq!(format!("{expr}"), "{name: 42}");
    }

    #[test]
    fn test_display_record_multiple_fields() {
        let expr = Expr::Record(vec![
            ("name".to_string(), Expr::Int(42)),
            ("age".to_string(), Expr::Int(30)),
        ]);
        assert_eq!(format!("{expr}"), "{name: 42, age: 30}");
    }

    #[test]
    fn test_display_record_mixed_types() {
        let expr = Expr::Record(vec![
            ("name".to_string(), Expr::Int(42)),
            ("active".to_string(), Expr::Bool(true)),
            ("count".to_string(), Expr::Var("x".to_string())),
        ]);
        assert_eq!(format!("{expr}"), "{name: 42, active: true, count: x}");
    }

    // Test FieldAccess expression
    #[test]
    fn test_expr_field_access() {
        let expr = Expr::FieldAccess(
            Box::new(Expr::Var("person".to_string())),
            "name".to_string(),
        );
        assert_eq!(
            expr,
            Expr::FieldAccess(
                Box::new(Expr::Var("person".to_string())),
                "name".to_string(),
            )
        );
    }

    #[test]
    fn test_expr_field_access_nested() {
        let expr = Expr::FieldAccess(
            Box::new(Expr::FieldAccess(
                Box::new(Expr::Var("person".to_string())),
                "address".to_string(),
            )),
            "city".to_string(),
        );
        assert_eq!(
            expr,
            Expr::FieldAccess(
                Box::new(Expr::FieldAccess(
                    Box::new(Expr::Var("person".to_string())),
                    "address".to_string(),
                )),
                "city".to_string(),
            )
        );
    }

    #[test]
    fn test_display_field_access() {
        let expr = Expr::FieldAccess(
            Box::new(Expr::Var("person".to_string())),
            "name".to_string(),
        );
        assert_eq!(format!("{expr}"), "person.name");
    }

    #[test]
    fn test_display_field_access_nested() {
        let expr = Expr::FieldAccess(
            Box::new(Expr::FieldAccess(
                Box::new(Expr::Var("person".to_string())),
                "address".to_string(),
            )),
            "city".to_string(),
        );
        assert_eq!(format!("{expr}"), "person.address.city");
    }

    #[test]
    fn test_display_field_access_on_record() {
        let record = Expr::Record(vec![("name".to_string(), Expr::Int(42))]);
        let expr = Expr::FieldAccess(Box::new(record), "name".to_string());
        assert_eq!(format!("{expr}"), "{name: 42}.name");
    }

    // Test Pattern::Record
    #[test]
    fn test_pattern_record_empty() {
        let pat = Pattern::Record(vec![]);
        assert_eq!(pat, Pattern::Record(vec![]));
    }

    #[test]
    fn test_pattern_record_single_field() {
        let pat = Pattern::Record(vec![("name".to_string(), Pattern::Var("n".to_string()))]);
        assert_eq!(
            pat,
            Pattern::Record(vec![("name".to_string(), Pattern::Var("n".to_string()))])
        );
    }

    #[test]
    fn test_pattern_record_multiple_fields() {
        let pat = Pattern::Record(vec![
            ("name".to_string(), Pattern::Var("n".to_string())),
            ("age".to_string(), Pattern::Var("a".to_string())),
        ]);
        assert_eq!(
            pat,
            Pattern::Record(vec![
                ("name".to_string(), Pattern::Var("n".to_string())),
                ("age".to_string(), Pattern::Var("a".to_string())),
            ])
        );
    }

    #[test]
    fn test_pattern_record_with_wildcard() {
        let pat = Pattern::Record(vec![
            ("name".to_string(), Pattern::Var("n".to_string())),
            ("age".to_string(), Pattern::Wildcard),
        ]);
        assert_eq!(
            pat,
            Pattern::Record(vec![
                ("name".to_string(), Pattern::Var("n".to_string())),
                ("age".to_string(), Pattern::Wildcard),
            ])
        );
    }

    #[test]
    fn test_pattern_record_nested() {
        let inner_pat = Pattern::Record(vec![("x".to_string(), Pattern::Var("n".to_string()))]);
        let outer_pat = Pattern::Record(vec![("inner".to_string(), inner_pat.clone())]);
        assert_eq!(
            outer_pat,
            Pattern::Record(vec![("inner".to_string(), inner_pat)])
        );
    }

    #[test]
    fn test_display_pattern_record_empty() {
        let pat = Pattern::Record(vec![]);
        assert_eq!(format!("{pat}"), "{}");
    }

    #[test]
    fn test_display_pattern_record_single_field() {
        let pat = Pattern::Record(vec![("name".to_string(), Pattern::Var("n".to_string()))]);
        assert_eq!(format!("{pat}"), "{name: n}");
    }

    #[test]
    fn test_display_pattern_record_multiple_fields() {
        let pat = Pattern::Record(vec![
            ("name".to_string(), Pattern::Var("n".to_string())),
            ("age".to_string(), Pattern::Var("a".to_string())),
        ]);
        assert_eq!(format!("{pat}"), "{name: n, age: a}");
    }

    #[test]
    fn test_display_pattern_record_with_wildcard() {
        let pat = Pattern::Record(vec![
            ("name".to_string(), Pattern::Var("n".to_string())),
            ("age".to_string(), Pattern::Wildcard),
        ]);
        assert_eq!(format!("{pat}"), "{name: n, age: _}");
    }

    #[test]
    fn test_display_pattern_record_with_literal() {
        let pat = Pattern::Record(vec![
            ("status".to_string(), Pattern::Literal(Literal::Int(1))),
            ("name".to_string(), Pattern::Var("n".to_string())),
        ]);
        assert_eq!(format!("{pat}"), "{status: 1, name: n}");
    }

    #[test]
    fn test_record_clone() {
        let expr = Expr::Record(vec![("name".to_string(), Expr::Int(42))]);
        let cloned = expr.clone();
        assert_eq!(expr, cloned);
    }

    #[test]
    fn test_field_access_clone() {
        let expr = Expr::FieldAccess(
            Box::new(Expr::Var("person".to_string())),
            "name".to_string(),
        );
        let cloned = expr.clone();
        assert_eq!(expr, cloned);
    }

    #[test]
    fn test_pattern_record_clone() {
        let pat = Pattern::Record(vec![("name".to_string(), Pattern::Var("n".to_string()))]);
        let cloned = pat.clone();
        assert_eq!(pat, cloned);
    }
}
