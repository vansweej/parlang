/// Parser for the `ParLang` language using the combine parser combinator library
/// This implements a parser for ML-alike functional language syntax
use crate::ast::{
    BinOp, Decl, ExportItem, Expr, ImportDecl, ImportItem, ImportList, Literal, Members, Pattern,
    Program, TypeAnnotation,
};
use crate::depth::{check_program_depth, depth_error, nesting_error, MAX_AST_DEPTH};
use crate::fixity::{
    current_fixities, resolve_signed, tolerate, with_parse_state, Assoc, Fixity, FixityTable,
    InfixOp, Operand,
};
use crate::fixity::{
    depth_exceeded, enter_nesting, leave_nesting, nesting_exceeded, record_depth_exceeded,
};
use combine::error::{Commit, StreamError};
use combine::parser::char::{alpha_num, letter, string};
use combine::stream::StreamErrorFor;
use combine::{
    attempt, between, choice, many, many1, optional, parser, token, EasyParser, ParseError, Parser,
    Stream,
};

/// A single constructor's declared payload type list: `T1 T2 ...`
type CtorSignature = (String, Vec<TypeAnnotation>);
/// An additional `| Ctor T1 T2 ...` clause after the first constructor in a
/// `type` definition, as `(pipe_token, ctor_name, ctor_payload_types)`.
type AdditionalCtor = (char, String, Vec<TypeAnnotation>);
/// One step in a chained tuple-projection or field-access expression.
enum ProjectionStep {
    /// `.n`: tuple projection at index `n`.
    Index(usize),
    /// `.name`: record field access.
    Field(String),
}
/// Helper function to check if a string starts with an uppercase ASCII character.
/// Used to distinguish concrete types (Int, Bool) from type variables (a, b).
fn starts_with_uppercase(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
}

/// Parse a line comment starting with two dashes and extending to (but not
/// including) the end of the line.
///
/// The two-dash marker is only committed once fully matched, so a lone dash,
/// an arrow, or a closing comment marker remain available to other parsers.
fn line_comment<Input>() -> impl Parser<Input, Output = ()>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    (
        string("--"),
        combine::skip_many(combine::satisfy(|c: char| c != '\n')),
    )
        .map(|_| ())
}

parser! {
    /// Parse a block comment delimited by an opening and closing marker,
    /// supporting proper nesting of inner block comments.
    ///
    /// An unterminated block comment results in a parse failure rather than
    /// consuming the remainder of the input silently.
    ///
    /// Termination invariant: every iteration of the inner scan consumes at least
    /// one token - the `not_followed_by` guard is combined with `any()`, so the
    /// parser always makes forward progress and cannot loop without advancing.
    /// The closing `-}` is mandatory, so an unterminated `{-` produces a parse
    /// error rather than hanging or silently consuming to end of input.
    fn block_comment[Input]()(Input) -> ()
    where [Input: Stream<Token = char>]
    {
        (
            string("{-"),
            nested(combine::skip_many(choice((
                attempt(block_comment()),
                combine::parser::combinator::not_followed_by(string("-}"))
                    .with(combine::any().map(|_| ())),
            )))),
            string("-}"),
        )
            .map(|_| ())
    }
}

/// Parse zero or more whitespace characters, line comments, and block
/// comments, treating all of them as insignificant separators between
/// tokens.
fn spaces<Input>() -> impl Parser<Input, Output = ()>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    combine::skip_many(choice((
        combine::satisfy(|c: char| c.is_whitespace()).map(|_| ()),
        attempt(line_comment()),
        attempt(block_comment()),
    )))
}

/// Parse an integer literal
fn int<Input>() -> impl Parser<Input, Output = Expr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    // Parse digits and convert to i64
    let number = many1(combine::parser::char::digit()).and_then(|s: String| {
        s.parse::<i64>()
            .map_err(|_| StreamErrorFor::<Input>::unexpected_static_message("integer overflow"))
    });

    (optional(token('-')), number).map(|(sign, n)| {
        if sign.is_some() {
            Expr::Int(-n)
        } else {
            Expr::Int(n)
        }
    })
}

/// Parse a floating point literal
fn float<Input>() -> impl Parser<Input, Output = Expr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    // Parse optional sign, digits, then check for ".digit" pattern
    // This ensures we only consume input if we can parse a complete float
    (
        optional(token('-')),
        many1(combine::parser::char::digit()),
        // Use attempt to ensure backtracking if the dot+digits pattern fails
        attempt((
            token('.'),
            combine::parser::combinator::look_ahead(combine::parser::char::digit()),
            many1(combine::parser::char::digit()),
        )),
    )
        .and_then(
            |(sign, int_part, (_dot, _lookahead, frac_part)): (
                Option<char>,
                String,
                (char, char, String),
            )| {
                let num_str = format!(
                    "{}{}.{}",
                    if sign.is_some() { "-" } else { "" },
                    int_part,
                    frac_part
                );
                num_str.parse::<f64>().map_err(|_| {
                    StreamErrorFor::<Input>::unexpected_static_message("invalid float")
                })
            },
        )
        .map(Expr::Float)
}

/// Parse a boolean literal
fn bool_literal<Input>() -> impl Parser<Input, Output = Expr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    choice((
        attempt(string("true")).map(|_| Expr::Bool(true)),
        attempt(string("false")).map(|_| Expr::Bool(false)),
    ))
}

/// Parse a character literal
fn char_literal<Input>() -> impl Parser<Input, Output = Expr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    between(
        token('\''),
        token('\''),
        choice((
            attempt(token('\\').with(choice((
                token('n').map(|_| '\n'),
                token('t').map(|_| '\t'),
                token('r').map(|_| '\r'),
                token('\\').map(|_| '\\'),
                token('\'').map(|_| '\''),
                token('"').map(|_| '"'),
            )))),
            combine::satisfy(|c: char| c != '\'' && c != '\\'),
        )),
    )
    .map(Expr::Char)
}

/// Parse a single character inside a string literal, handling escape sequences
fn string_char<Input>() -> impl Parser<Input, Output = char>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    choice((
        // Handle escape sequences
        attempt(token('\\').with(choice((
            token('n').map(|_| '\n'),
            token('t').map(|_| '\t'),
            token('r').map(|_| '\r'),
            token('\\').map(|_| '\\'),
            token('"').map(|_| '"'),
            token('\'').map(|_| '\''),
            token('0').map(|_| '\0'),
        )))),
        // Regular character (not quote or backslash)
        combine::satisfy(|c: char| c != '"' && c != '\\'),
    ))
}

/// Parse a raw string for use in `import` declarations (module paths)
///
/// Unlike `string_literal()`, this parser returns a `String` directly without
/// desugaring and does not process escape sequences. This is specifically for
/// parsing the module paths of `import "path"` declarations, where we need
/// the literal string value to resolve the file.
///
/// Use `string_literal()` for string literals in expressions that should desugar
/// to `List Char`.
fn raw_string<Input>() -> impl Parser<Input, Output = String>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    between(
        token('"'),
        token('"'),
        many(combine::satisfy(|c: char| c != '"')),
    )
}

/// Parse a string literal and desugar it to List Char (Cons/Nil constructors)
///
/// String literals are syntactic sugar for lists of characters:
/// - "abc" desugars to: Cons 'a' (Cons 'b' (Cons 'c' Nil))
/// - "" desugars to: Nil
///
/// This function parses the string and builds the appropriate nested Constructor/App structure.
fn string_literal<Input>() -> impl Parser<Input, Output = Expr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    between(token('"'), token('"'), many(string_char())).map(|chars: Vec<char>| {
        // Desugar string to List Char
        // Empty string becomes Nil
        // "abc" becomes Cons 'a' (Cons 'b' (Cons 'c' Nil))
        desugar_string_to_list(chars)
    })
}

/// Helper function to desugar a vector of characters into a List Char expression
///
/// Builds nested Cons and Nil constructors:
/// - [] -> Nil
/// - `['a', 'b', 'c']` -> Cons 'a' (Cons 'b' (Cons 'c' Nil))
///
/// In AST form:
/// - Nil is: Constructor("Nil", [])
/// - Cons 'a' rest is: Constructor("Cons", [Char('a'), rest])
fn desugar_string_to_list(chars: Vec<char>) -> Expr {
    // Build from right to left, starting with Nil
    chars.into_iter().rev().fold(
        // Base case: Nil constructor
        Expr::Constructor("Nil".to_string(), vec![]),
        |acc, c| {
            // Cons char acc
            Expr::Constructor("Cons".to_string(), vec![Expr::Char(c), acc])
        },
    )
}

/// Parse a raw identifier string (including keywords)
fn raw_identifier<Input>() -> impl Parser<Input, Output = String>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    (
        letter(),
        many1(alpha_num().or(token('_'))).or(combine::value(String::new())),
    )
        .map(|(first, rest): (char, String)| format!("{first}{rest}"))
        .skip(combine::not_followed_by(alpha_num().or(token('_'))))
}

/// Reserved keywords that cannot be used as identifiers; also consumed by the editor-grammar tests.
pub const KEYWORDS: &[&str] = &[
    "let", "in", "if", "then", "else", "fun", "true", "false", "rec", "match", "with", "type",
    "data", "class", "instance", "where", "do", "infix", "infixl", "infixr", "import", "module",
];

/// Parse an identifier (variable name) - ensures it's not a keyword
fn identifier<Input>() -> impl Parser<Input, Output = String>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    raw_identifier().then(|name: String| {
        // Reject keywords by returning a failing parser
        if KEYWORDS.contains(&name.as_str()) {
            // Use a parser that will never succeed to reject keywords
            combine::unexpected("keyword")
                .map(move |()| name.clone())
                .right()
        } else {
            combine::value(name).left()
        }
    })
}

/// Parse a variable reference
fn variable<Input>() -> impl Parser<Input, Output = Expr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    identifier().map(Expr::Var)
}

/// Characters that may form a symbolic operator, apart from `-`.
///
/// `.` is excluded because it introduces projections; `-` is handled by
/// `operator_symbol` so that it never swallows a literal sign or a comment.
const OPERATOR_CHARS: &str = "!#$%&*+/<=>?@\\^|~:";

/// Symbolic spellings reserved by the syntax. They are never an infix
/// operator, an operator value or a binding name, so an infix chain stops in
/// front of them and `let`, `match`, `do` and type annotations still see them.
/// Every spelling that starts with `:` is reserved as well (see
/// `classify_operator`).
const RESERVED_OPERATORS: &[&str] = &["=", "->", "<-", "=>", "|", ":", "\\", "@", "~"];

/// Left parameter of the eta-expansion of a built-in operator value such as
/// `(+)`; the `$` prefix makes it unwritable in source programs.
const OPERATOR_LEFT_PARAM: &str = "$lhs";

/// Right parameter of the eta-expansion of a built-in operator value.
const OPERATOR_RIGHT_PARAM: &str = "$rhs";

/// Parse the raw spelling of a symbolic operator (maximal munch).
///
/// A `-` belongs to the operator only when it is followed by neither a digit
/// nor another `-`: `x <-1` lexes as `<` then the literal `-1`, and `--`
/// always starts a comment.
fn operator_symbol<Input>() -> impl Parser<Input, Output = String>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    many1::<String, _, _>(choice((
        combine::satisfy(|c: char| OPERATOR_CHARS.contains(c)),
        // `attempt`: a `-` that starts a literal or a comment must stay
        // unconsumed for the operand or the comment parser.
        attempt(token('-').skip(combine::not_followed_by(
            combine::parser::char::digit().or(token('-')),
        ))),
    )))
}

/// Parse a prefix negation sign in operand position.
///
/// The sign is a `-` followed by neither a digit, another `-` nor an
/// operator character, so `-1` stays a literal, `--` a comment and `-|` an
/// operator. Wrapped in `attempt` so a rejected `-` stays unconsumed.
fn negation_sign<Input>() -> impl Parser<Input, Output = char>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    attempt(
        token('-').skip(combine::not_followed_by(
            combine::parser::char::digit()
                .or(token('-'))
                .or(combine::satisfy(|c: char| OPERATOR_CHARS.contains(c))),
        )),
    )
    .skip(spaces())
}

/// Parse an operand of an infix chain: an application-level expression,
/// optionally preceded by a prefix negation sign. Fixity resolution decides
/// how much of the chain the negation covers.
fn signed_operand<Input>() -> impl Parser<Input, Output = Operand>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    attempt((negation_sign(), app_expr().skip(spaces())))
        .map(|(_, expr): (char, Expr)| Operand {
            negated: true,
            expr,
        })
        .or(app_expr().skip(spaces()).map(Operand::plain))
}

/// Classify an operator spelling: `None` for a reserved spelling (including
/// every spelling that starts with `:`, kept free for constructor
/// operators), a built-in `BinOp` for the ten built-in operators, and a user
/// operator otherwise.
fn classify_operator(symbol: &str) -> Option<InfixOp> {
    if symbol.starts_with(':') || RESERVED_OPERATORS.contains(&symbol) {
        return None;
    }
    let builtin = match symbol {
        "+" => BinOp::Add,
        "-" => BinOp::Sub,
        "*" => BinOp::Mul,
        "/" => BinOp::Div,
        "==" => BinOp::Eq,
        "!=" => BinOp::Neq,
        "<" => BinOp::Lt,
        "<=" => BinOp::Le,
        ">" => BinOp::Gt,
        ">=" => BinOp::Ge,
        _ => return Some(InfixOp::User(symbol.to_string())),
    };
    Some(InfixOp::Builtin(builtin))
}

/// Parse the composition operator: a `.` immediately followed by whitespace,
/// and nothing else. Any other `.` is left to projections, qualified names
/// and float literals, which run before an operator position is reached, so
/// this never changes an input that parsed before composition existed.
fn composition_operator<Input>() -> impl Parser<Input, Output = InfixOp>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    attempt(
        token('.').skip(combine::parser::combinator::look_ahead(combine::satisfy(
            char::is_whitespace,
        ))),
    )
    .map(|_: char| InfixOp::Compose)
}

/// Parse an infix operator in operator position: the composition operator,
/// a symbolic operator that is not reserved, or an identifier between
/// backticks.
///
/// Wrapped in `attempt` (once per operator position, as the former comparison
/// layer was) so a reserved spelling such as `|` or `->` is left unconsumed.
fn infix_operator<Input>() -> impl Parser<Input, Output = InfixOp>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    attempt(choice((
        composition_operator(),
        qualified_operator().map(InfixOp::User),
        operator_symbol().and_then(|symbol: String| {
            classify_operator(&symbol).ok_or_else(|| {
                StreamErrorFor::<Input>::unexpected_static_message("reserved operator")
            })
        }),
        between(token('`'), token('`'), qualified_value().or(identifier())).map(InfixOp::User),
    )))
}

/// Eta-expand a built-in operator into a curried two-argument function,
/// `fun $lhs -> fun $rhs -> $lhs op $rhs`.
fn eta_expand_builtin(op: BinOp) -> Expr {
    let body = Expr::BinOp(
        op,
        Box::new(Expr::Var(OPERATOR_LEFT_PARAM.to_string())),
        Box::new(Expr::Var(OPERATOR_RIGHT_PARAM.to_string())),
    );
    Expr::Fun(
        OPERATOR_LEFT_PARAM.to_string(),
        None,
        Box::new(Expr::Fun(
            OPERATOR_RIGHT_PARAM.to_string(),
            None,
            Box::new(body),
        )),
    )
}

/// Parse a parenthesised operator used as a value: `(<+>)` is the variable
/// `<+>`, and a built-in such as `(+)` is eta-expanded. Spaces are allowed
/// inside the parentheses. Callers wrap it in `attempt` so `(-1)`, `()` and
/// tuples fall through to `tuple_or_paren`.
fn operator_value<Input>() -> impl Parser<Input, Output = Expr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    between(
        token('(').skip(spaces()),
        token(')'),
        choice((
            qualified_operator().map(Expr::Var),
            // `(-)` is the subtraction function; it is only accepted when the
            // `-` is immediately followed by `)`, since `(- e)` is a prefix
            // negation and `(- )` is ambiguous between the two.
            attempt(
                token('-').skip(combine::not_followed_by(combine::satisfy(|c: char| {
                    c != ')'
                }))),
            )
            .map(|_| eta_expand_builtin(BinOp::Sub)),
            operator_symbol()
                .and_then(|symbol: String| match classify_operator(&symbol) {
                    Some(InfixOp::User(name)) => Ok(Expr::Var(name)),
                    Some(InfixOp::Builtin(BinOp::Sub)) => {
                        Err(StreamErrorFor::<Input>::unexpected_static_message(
                            "ambiguous with prefix negation",
                        ))
                    }
                    Some(InfixOp::Builtin(op)) => Ok(eta_expand_builtin(op)),
                    Some(InfixOp::Compose) | None => Err(
                        StreamErrorFor::<Input>::unexpected_static_message("reserved operator"),
                    ),
                })
                .skip(spaces()),
        )),
    )
}

/// Parse a binding name: an identifier, or a parenthesised user operator
/// such as `(<+>)` (spaces allowed inside the parentheses). Built-in and
/// reserved operators cannot be bound.
fn binder_name<Input>() -> impl Parser<Input, Output = String>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    identifier().or(
        // `attempt`: a rejected operator must not commit the enclosing binder.
        attempt(
            between(
                token('(').skip(spaces()),
                token(')'),
                operator_symbol().skip(spaces()),
            )
            .and_then(|symbol: String| match classify_operator(&symbol) {
                Some(InfixOp::User(name)) => Ok(name),
                _ => Err(StreamErrorFor::<Input>::unexpected_static_message(
                    "built-in or reserved operator cannot be bound",
                )),
            }),
        ),
    )
}

/// Parse a constructor name (starts with uppercase)
fn constructor_name<Input>() -> impl Parser<Input, Output = String>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    (
        combine::parser::char::upper(),
        many::<String, _, _>(alpha_num().or(token('_'))),
    )
        .map(|(first, rest): (char, String)| format!("{first}{rest}"))
        .skip(combine::not_followed_by(alpha_num().or(token('_'))))
}

/// Parse a constructor as an expression (without arguments)
fn constructor<Input>() -> impl Parser<Input, Output = Expr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    constructor_name().map(|name| Expr::Constructor(name, vec![]))
}

/// Parse the qualifier of a qualified name: an uppercase alias directly
/// followed by `.` (no spaces), returning the alias. Only used inside an
/// `attempt` together with the name after the dot.
fn qualifier<Input>() -> impl Parser<Input, Output = String>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    constructor_name().skip(token('.'))
}

/// Parse a qualified value name such as `M.f` into the string `"M.f"`.
/// Consumes nothing when it does not match.
fn qualified_value<Input>() -> impl Parser<Input, Output = String>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    attempt(
        (qualifier(), identifier()).and_then(|(alias, name): (String, String)| {
            if starts_with_uppercase(&name) {
                Err(StreamErrorFor::<Input>::unexpected_static_message(
                    "qualified value",
                ))
            } else {
                Ok(format!("{alias}.{name}"))
            }
        }),
    )
}

/// Parse a qualified constructor, type or class name such as `M.Cons` into
/// the string `"M.Cons"`. Consumes nothing when it does not match.
fn qualified_upper<Input>() -> impl Parser<Input, Output = String>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    attempt((qualifier(), constructor_name()).map(|(alias, name)| format!("{alias}.{name}")))
}

/// Parse a qualified user operator such as `M.++` into the string `"M.++"`.
/// A qualified built-in or reserved spelling (`M.+`, `M.->`) does not match.
/// Consumes nothing when it does not match.
fn qualified_operator<Input>() -> impl Parser<Input, Output = String>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    attempt(
        (qualifier(), operator_symbol()).and_then(|(alias, symbol): (String, String)| {
            match classify_operator(&symbol) {
                Some(InfixOp::User(op)) => Ok(format!("{alias}.{op}")),
                _ => Err(StreamErrorFor::<Input>::unexpected_static_message(
                    "qualified operators must be user-defined",
                )),
            }
        }),
    )
}

/// Succeed without consuming input unless the next characters are `.` and
/// an operator character, as in the tail of `M.++`, so the `M` there is never
/// taken as an operand.
fn not_operator_tail<Input>() -> impl Parser<Input, Output = ()>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    combine::not_followed_by(attempt(token('.').with(combine::satisfy(|c: char| {
        c == '-' || OPERATOR_CHARS.contains(c)
    }))))
}

/// Parse a qualified export item: `M.f`, `(M.++)`, `M.T` or `M.T(..)`.
fn qualified_export_item<Input>() -> impl Parser<Input, Output = ImportItem>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    choice((
        qualified_upper()
            .skip(spaces())
            .and(optional(member_list()))
            .map(|(name, members)| ImportItem::Entity {
                name,
                members: members.unwrap_or(Members::NameOnly),
            }),
        qualified_value().skip(spaces()).map(ImportItem::Value),
        attempt(between(
            token('(').skip(spaces()),
            token(')'),
            qualified_operator().skip(spaces()),
        ))
        .skip(spaces())
        .map(ImportItem::Value),
    ))
}

/// Parse a fixity keyword as a whole word: `infixl`, `infixr` or `infix`.
fn fixity_keyword<Input>() -> impl Parser<Input, Output = Assoc>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    attempt(
        raw_identifier().and_then(|word: String| match word.as_str() {
            "infixl" => Ok(Assoc::Left),
            "infixr" => Ok(Assoc::Right),
            "infix" => Ok(Assoc::NonAssoc),
            _ => Err(StreamErrorFor::<Input>::unexpected_static_message(
                "fixity keyword",
            )),
        }),
    )
}

/// Parse an operator named in a fixity declaration: a user-defined symbolic
/// operator, or an identifier between backticks (stored without them).
fn fixity_operator<Input>() -> impl Parser<Input, Output = String>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    choice((
        operator_symbol().and_then(|symbol: String| match classify_operator(&symbol) {
            Some(InfixOp::User(name)) => Ok(name),
            _ => Err(StreamErrorFor::<Input>::unexpected_static_message(
                "a fixity declaration needs user-defined operators",
            )),
        }),
        between(token('`'), token('`'), identifier()),
    ))
}

/// Parse a top-level fixity declaration such as `infixl 6 <+>;` into
/// `Decl::Fixity`. The precedence is a single digit; an operator may appear
/// only once per declaration.
fn fixity_decl<Input>() -> impl Parser<Input, Output = Decl>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    (
        fixity_keyword().skip(spaces()),
        combine::parser::char::digit()
            .skip(combine::not_followed_by(combine::parser::char::digit()))
            .skip(spaces()),
        combine::sep_by1::<Vec<String>, _, _, _>(
            fixity_operator().skip(spaces()),
            token(',').skip(spaces()),
        ),
        token(';').skip(spaces()),
    )
        .and_then(|(assoc, digit, ops, _): (Assoc, char, Vec<String>, char)| {
            let Some(prec) = digit
                .to_digit(10)
                .and_then(|value| u8::try_from(value).ok())
            else {
                return Err(StreamErrorFor::<Input>::unexpected_static_message(
                    "fixity precedence must be a digit",
                ));
            };
            if ops
                .iter()
                .enumerate()
                .any(|(index, op)| ops[..index].contains(op))
            {
                return Err(StreamErrorFor::<Input>::unexpected_static_message(
                    "operator repeated in a fixity declaration",
                ));
            }
            Ok(Decl::Fixity { assoc, prec, ops })
        })
}

/// Match the exact word `expected` (a keyword or a contextual word such as
/// `qualified`) and the spaces after it. Wrapped in `attempt`, so a longer
/// word such as `modulo` or `importance` consumes nothing.
fn word<Input>(expected: &'static str) -> impl Parser<Input, Output = ()>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    attempt(raw_identifier().and_then(move |found: String| {
        if found == expected {
            Ok(())
        } else {
            Err(StreamErrorFor::<Input>::unexpected_static_message("word"))
        }
    }))
    .skip(spaces())
}

/// Parse the optional `deriving` clause of a top-level `data` declaration:
/// `deriving C` or `deriving (C1, C2)`, returning the class names as
/// written; no clause is an empty list. `deriving` is a contextual word,
/// not a keyword, so it stays usable as a value name.
fn deriving_clause<Input>() -> impl Parser<Input, Output = Vec<String>>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    let class_name = || qualified_upper().or(constructor_name()).skip(spaces());
    optional(word("deriving").with(choice((
        between(
            token('(').skip(spaces()),
            token(')').skip(spaces()),
            combine::sep_by1::<Vec<String>, _, _, _>(class_name(), token(',').skip(spaces())),
        ),
        class_name().map(|name| vec![name]),
    ))))
    .map(Option::unwrap_or_default)
}

/// Parse the member list after a type or class name in an import or export
/// item: `(..)` for all members, or `(A, m, (<+>))` for the named ones. An
/// empty list `()` means the bare name.
fn member_list<Input>() -> impl Parser<Input, Output = Members>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    let member_name = choice((constructor_name(), binder_name())).skip(spaces());
    between(
        token('(').skip(spaces()),
        token(')').skip(spaces()),
        choice((
            attempt(string("..")).skip(spaces()).map(|_| Members::All),
            combine::sep_by::<Vec<String>, _, _, _>(member_name, token(',').skip(spaces())).map(
                |names: Vec<String>| {
                    if names.is_empty() {
                        Members::NameOnly
                    } else {
                        Members::Listed(names)
                    }
                },
            ),
        )),
    )
}

/// Parse one import item: `T`, `T(..)`, `C(m)`, `f` or `(<+>)`. The
/// uppercase branch is tried first because `identifier` also accepts an
/// uppercase word.
fn import_item<Input>() -> impl Parser<Input, Output = ImportItem>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    choice((
        attempt(constructor_name().skip(spaces()))
            .and(optional(member_list()))
            .map(|(name, members)| ImportItem::Entity {
                name,
                members: members.unwrap_or(Members::NameOnly),
            }),
        binder_name().skip(spaces()).map(ImportItem::Value),
    ))
}

/// Parse one export item: `module M` or an import item.
fn export_item<Input>() -> impl Parser<Input, Output = ExportItem>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    choice((
        word("module")
            .with(constructor_name().skip(spaces()))
            .map(ExportItem::Module),
        qualified_export_item().map(ExportItem::Item),
        import_item().map(ExportItem::Item),
    ))
}

/// Parse a parenthesised, comma-separated, possibly empty list of `item`.
fn item_list<Input, P>(item: P) -> impl Parser<Input, Output = Vec<P::Output>>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
    P: Parser<Input>,
{
    between(
        token('(').skip(spaces()),
        token(')').skip(spaces()),
        combine::sep_by::<Vec<P::Output>, _, _, _>(item, token(',').skip(spaces())),
    )
}

/// Parse the optional `module (...);` export-list header.
fn module_header<Input>() -> impl Parser<Input, Output = Decl>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    word("module")
        .with(item_list(export_item()))
        .skip(token(';').skip(spaces()))
        .map(|exports| Decl::Module { exports })
}

/// Parse the head of an import after the `import` keyword: the path and the
/// optional alias. A qualified import needs an alias, because modules have no
/// names of their own: `qualified "p" as M`.
fn import_head<Input>() -> impl Parser<Input, Output = (bool, String, Option<String>)>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    let alias_clause = || word("as").with(constructor_name().skip(spaces()));
    choice((
        word("qualified")
            .with((raw_string().skip(spaces()), alias_clause()))
            .map(|(path, alias)| (true, path, Some(alias))),
        (raw_string().skip(spaces()), optional(alias_clause()))
            .map(|(path, alias)| (false, path, alias)),
    ))
}

/// Parse `import [qualified] "path" [as M] [[hiding] (items)];`.
fn import_decl<Input>() -> impl Parser<Input, Output = Decl>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    let items = optional(choice((
        word("hiding")
            .with(item_list(import_item()))
            .map(ImportList::Hiding),
        item_list(import_item()).map(ImportList::Only),
    )))
    .map(|items| items.unwrap_or(ImportList::All));
    (word("import"), import_head(), items)
        .skip(token(';').skip(spaces()))
        .map(|((), (qualified, path, alias), items)| {
            Decl::Import(ImportDecl {
                path,
                qualified,
                alias,
                items,
            })
        })
}

/// Name of the parameter bound by a desugared operator section. It begins
/// with `$`, which the lexer never accepts in an identifier, so user code
/// cannot write or capture it. The other synthetic names are `$lhs` and
/// `$rhs` (eta-expanded built-in operators) and `$compose_f`, `$compose_g`
/// and `$compose_x` (`crate::fixity::compose_function`).
const SECTION_PARAM: &str = "$sec";

/// The first element read inside parentheses, before any `,`.
enum ParenItem {
    /// An ordinary expression, such as `e` or `a + b`.
    Plain(Expr),
    /// A desugared left section, such as `(a +)`. It cannot be a tuple element.
    LeftSection(Expr),
}

/// Returns the `(left, right)` operands of a resolved infix node at the root
/// of `expr`. Handles `Expr::BinOp` and a user operator applied as
/// `App(App(Var op, l), r)`.
fn root_operands(expr: &Expr) -> Option<(&Expr, &Expr)> {
    match expr {
        Expr::BinOp(_, lhs, rhs) => Some((lhs, rhs)),
        Expr::App(fun, rhs) => match fun.as_ref() {
            Expr::App(head, lhs)
                if matches!(head.as_ref(), Expr::Var(_))
                    || crate::fixity::is_compose_function(head) =>
            {
                Some((lhs, rhs))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Returns `true` when `expr` is exactly the `SECTION_PARAM` placeholder.
fn is_section_param(expr: &Expr) -> bool {
    matches!(expr, Expr::Var(name) if name == SECTION_PARAM)
}

/// Builds `fun $sec -> body` with no parameter annotation.
fn section_fun(body: Expr) -> Expr {
    Expr::Fun(SECTION_PARAM.to_string(), None, Box::new(body))
}

/// [`resolve_signed`] with the installed fixities, unless the chain has
/// [`MAX_AST_DEPTH`] or more operators: fixity resolution recurses per
/// operator of a right-nested chain and the result is as deep as the chain,
/// so such a chain is recorded (the parse then fails with the expression
/// depth error) and a placeholder is returned instead.
fn resolve_chain(
    first: Operand,
    rest: Vec<(InfixOp, Operand)>,
) -> Result<Expr, crate::fixity::FixityError> {
    if rest.len() >= MAX_AST_DEPTH {
        record_depth_exceeded();
        return Ok(Expr::Tuple(Vec::new()));
    }
    resolve_signed(&current_fixities(), first, rest)
}

/// Turns the left section `(first op1 e1 ... op)` into
/// `fun $sec -> first op1 e1 ... op $sec`. The section operator `op` must
/// end up at the root of the resolved tree.
fn resolve_left_section(
    first: Operand,
    mut rest: Vec<(InfixOp, Operand)>,
    op: InfixOp,
) -> Result<Expr, String> {
    rest.push((op, Operand::plain(Expr::Var(SECTION_PARAM.to_string()))));
    let tree = resolve_chain(first, rest)
        .or_else(tolerate)
        .map_err(|err| err.to_string())?;
    match root_operands(&tree) {
        Some((_, rhs)) if is_section_param(rhs) => Ok(section_fun(tree)),
        _ => tolerate(
            "section operand must bind tighter than the section operator; add parentheses"
                .to_string(),
        ),
    }
}

/// Turns the right section `(op e1 op2 e2 ...)` into
/// `fun $sec -> $sec op e1 op2 e2 ...`. The section operator `op` must end up
/// at the root of the resolved tree. `section_operator` never yields the
/// built-in `-`, so `(- e)` reaches `paren_element` and is a negation.
fn resolve_right_section(
    op: InfixOp,
    first: Operand,
    rest: Vec<(InfixOp, Operand)>,
) -> Result<Expr, String> {
    let mut chain = Vec::with_capacity(rest.len() + 1);
    chain.push((op, first));
    chain.extend(rest);
    let section_param = Operand::plain(Expr::Var(SECTION_PARAM.to_string()));
    let tree = resolve_chain(section_param, chain)
        .or_else(tolerate)
        .map_err(|err| err.to_string())?;
    match root_operands(&tree) {
        Some((lhs, _)) if is_section_param(lhs) => Ok(section_fun(tree)),
        _ => tolerate(
            "section operand must bind tighter than the section operator; add parentheses"
                .to_string(),
        ),
    }
}

/// Classifies the operand list after the first operand of a paren element.
/// Returns the resolved operator chain, or a left section when only the last
/// operand is missing.
fn classify_paren_chain(
    first: Operand,
    rest: Vec<(InfixOp, Option<Operand>)>,
) -> Result<ParenItem, String> {
    let missing = rest.iter().filter(|(_, rhs)| rhs.is_none()).count();
    let last_missing = rest.last().is_some_and(|(_, rhs)| rhs.is_none());
    if missing == 0 {
        let chain = rest
            .into_iter()
            .filter_map(|(op, rhs)| rhs.map(|operand| (op, operand)))
            .collect();
        let tree = resolve_chain(first, chain)
            .or_else(tolerate)
            .map_err(|err| err.to_string())?;
        return Ok(ParenItem::Plain(tree));
    }
    if missing > 1 || !last_missing {
        return Err("operator is missing its right operand".to_string());
    }
    let mut chain = rest;
    let Some((section_op, _)) = chain.pop() else {
        return Err("operator is missing its right operand".to_string());
    };
    let complete = chain
        .into_iter()
        .filter_map(|(op, rhs)| rhs.map(|operand| (op, operand)))
        .collect();
    resolve_left_section(first, complete, section_op).map(ParenItem::LeftSection)
}

/// Parses the first element inside parentheses: an operator chain whose final
/// operand may be missing, which makes it a left section.
fn paren_element<Input>() -> impl Parser<Input, Output = ParenItem>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    (
        signed_operand(),
        many((infix_operator().skip(spaces()), optional(signed_operand()))),
    )
        .and_then(
            |(first, rest): (Operand, Vec<(InfixOp, Option<Operand>)>)| {
                classify_paren_chain(first, rest).map_err(StreamErrorFor::<Input>::message_format)
            },
        )
}

/// Parses the body of a right section `op e1 op2 e2 ...` that follows `(`.
/// It fails without consuming input when no section operator comes next; a
/// negative literal such as `-1` is never lexed as an operator.
fn right_section<Input>() -> impl Parser<Input, Output = Expr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    (
        section_operator().skip(spaces()),
        signed_operand(),
        many((infix_operator().skip(spaces()), signed_operand())),
    )
        .and_then(
            |(op, first, rest): (InfixOp, Operand, Vec<(InfixOp, Operand)>)| {
                resolve_right_section(op, first, rest)
                    .map_err(StreamErrorFor::<Input>::message_format)
            },
        )
}

/// Parse the operator that opens a right section: any infix operator except
/// the built-in `-`, which in that position is a prefix negation instead.
///
/// Wrapped in `attempt` so a leading `-` stays unconsumed for
/// `paren_element`.
fn section_operator<Input>() -> impl Parser<Input, Output = InfixOp>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    attempt(infix_operator().and_then(|op: InfixOp| {
        if op == InfixOp::Builtin(BinOp::Sub) {
            Err(StreamErrorFor::<Input>::unexpected_static_message(
                "prefix negation",
            ))
        } else {
            Ok(op)
        }
    }))
}

/// Parse a tuple or parenthesized expression.
///
/// Accepts:
/// - `()` (the empty tuple)
/// - `(e)` (grouping)
/// - `(e1, e2, ...)` (tuples)
/// - right sections `(op e)`, which become `fun $sec -> $sec op e`
/// - left sections `(e op)`, which become `fun $sec -> e op $sec`
///
/// `(- e)` is the negation of `e`, never a section. A section cannot be a
/// tuple element.
fn tuple_or_paren<Input>() -> impl Parser<Input, Output = Expr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    between(
        token('(').skip(spaces()),
        token(')'),
        choice((
            right_section(),
            (
                optional(paren_element()),
                many(token(',').skip(spaces()).with(expr().skip(spaces()))),
            )
                .and_then(|(first, rest): (Option<ParenItem>, Vec<Expr>)| {
                    let result = match first {
                        None => Ok(Expr::Tuple(vec![])),
                        Some(ParenItem::Plain(item) | ParenItem::LeftSection(item))
                            if rest.is_empty() =>
                        {
                            Ok(item)
                        }
                        Some(ParenItem::LeftSection(_)) => {
                            Err("a section cannot be a tuple element; parenthesise it".to_string())
                        }
                        Some(ParenItem::Plain(item)) => {
                            let mut items = vec![item];
                            items.extend(rest);
                            Ok(Expr::Tuple(items))
                        }
                    };
                    result.map_err(StreamErrorFor::<Input>::message_format)
                }),
        )),
    )
}

/// Parse a record literal: { field1: expr1, field2: expr2 }
fn record<Input>() -> impl Parser<Input, Output = Expr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    between(
        token('{').skip(spaces()),
        token('}'),
        combine::sep_by(
            (
                identifier().skip(spaces()),
                token(':').skip(spaces()),
                expr().skip(spaces()),
            )
                .map(|(name, _, expr)| (name, expr)),
            token(',').skip(spaces()),
        ),
    )
    .map(Expr::Record)
}

parser! {
    fn atom[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        choice((
            attempt(bool_literal()),
            attempt(string_literal()),  // String before char to avoid quote conflicts
            attempt(char_literal()),
            attempt(float()),
            attempt(int()),
            attempt(record()),
            qualified_value().map(Expr::Var),
            qualified_upper().map(|name| Expr::Constructor(name, vec![])),
            // `not_operator_tail`: in `a M.++ b`, `M` qualifies the operator
            // (`identifier` also accepts an uppercase word, so the variable
            // branch needs the guard as well).
            attempt(constructor().skip(not_operator_tail())), // Try constructor before variable
            attempt(variable().skip(not_operator_tail())),
            // `attempt`: `(-1)`, `()` and tuples must fall through to `tuple_or_paren`.
            attempt(operator_value()),
            attempt(tuple_or_paren()),
        ))
    }
}

parser! {
    /// Parses a single lambda parameter.
    ///
    /// Two shapes are accepted:
    ///
    /// * a bare identifier, e.g. `x`, which carries no type annotation; and
    /// * a parenthesised, annotated parameter, e.g. `(x : Int)`.
    ///
    /// Only the parenthesised shape may carry a type annotation. The closing
    /// `)` delimits the annotation, so an arrow type such as `Int -> Int`
    /// needs no extra parentheses: `(f : Int -> Int)` parses as one parameter.
    /// A bare parameter deliberately cannot carry an annotation, so
    /// `fun x : T -> e` is a parse error.
    fn fun_param[Input]()(Input) -> (String, Option<TypeAnnotation>)
    where [Input: Stream<Token = char>]
    {
        choice((
            // Parenthesised, annotated parameter: `(name : type)`.
            // The closing paren ends the type, so arrow types are fine here.
            // No `attempt`: `(` can never start an identifier, so the bare
            // fallback can never succeed once `(` is consumed (AGENTS.md: use
            // attempt() sparingly).
            between(
                token('(').skip(spaces()),
                token(')').skip(spaces()),
                (
                    identifier().skip(spaces()),
                    token(':').skip(spaces()),
                    type_annotation().skip(spaces()),
                ),
            )
            .map(|(name, _colon, ty)| (name, Some(ty))),
            // Bare parameter: just an identifier, never annotated.
            identifier().skip(spaces()).map(|name| (name, None)),
        ))
    }
}

parser! {
    /// Parses a lambda: `fun <param> -> <body>`.
    ///
    /// `<param>` is produced by `fun_param` and may be a bare identifier or
    /// a parenthesised annotated parameter such as `(x : Int)`.
    fn fun_expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        (
            string("fun").skip(spaces()),
            fun_param(),
            string("->").skip(spaces()),
            expr(),
        )
            .map(|(_fun, (param, ty_ann), _arrow, body)| {
                Expr::Fun(param, ty_ann, Box::new(body))
            })
    }
}

parser! {
    fn rec_expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        (
            string("rec").skip(spaces()),
            identifier().skip(spaces()),
            string("->").skip(spaces()),
            expr(),
        )
            .map(|(_, name, _, body)| Expr::Rec(name, Box::new(body)))
    }
}

/// Parse a type expression atom (Int, Bool, or type alias reference)
fn type_atom<Input>() -> impl Parser<Input, Output = crate::ast::TypeExpr>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
{
    choice((
        attempt(string("Int")).map(|_| crate::ast::TypeExpr::Int),
        attempt(string("Bool")).map(|_| crate::ast::TypeExpr::Bool),
        // Parenthesized type expression
        attempt(between(
            token('(').skip(spaces()),
            token(')'),
            nested(type_expr()).skip(spaces()),
        )),
        identifier().map(crate::ast::TypeExpr::Alias),
    ))
}

parser! {
    fn type_expr[Input]()(Input) -> crate::ast::TypeExpr
    where [Input: Stream<Token = char>]
    {
        // Parse left-associative function types: T1 -> T2 -> T3 is (T1 -> (T2 -> T3))
        // We parse the first type, then optionally parse "-> type_expr"
        (
            type_atom().skip(spaces()),
            optional(
                string("->").skip(spaces())
                    .with(nested(type_expr()))
            ),
        )
            .map(|(arg, ret_opt)| {
                match ret_opt {
                    None => arg,
                    Some(ret) => crate::ast::TypeExpr::Fun(Box::new(arg), Box::new(ret)),
                }
            })
    }
}

parser! {
    fn type_header[Input]()(Input) -> (String, crate::ast::TypeExpr)
    where [Input: Stream<Token = char>]
    {
        (
            string("type").skip(spaces()),
            identifier().skip(spaces()),
            token('=').skip(spaces()),
            type_expr().skip(spaces()),
        )
            .map(|(_, name, _, ty_expr)| (name, ty_expr))
    }
}

parser! {
    fn type_alias_expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        (
            type_header(),
            string("in").skip(spaces()),
            expr(),
        )
            .map(|((name, ty_expr), _, body)| Expr::TypeAlias(name, ty_expr, Box::new(body)))
    }
}

// Parse type annotations for sum type definitions
parser! {
    fn type_annotation[Input]()(Input) -> TypeAnnotation
    where [Input: Stream<Token = char>]
    {
        // Parse function types: a -> b
        (
            type_annotation_atom().skip(spaces()),
            optional(
                string("->").skip(spaces())
                    .with(nested(type_annotation()))
            ),
        )
            .map(|(arg, ret_opt)| {
                match ret_opt {
                    None => arg,
                    Some(ret) => TypeAnnotation::Fun(Box::new(arg), Box::new(ret)),
                }
            })
    }
}

// Parse atomic type annotation (concrete type, type variable, or applied type)
parser! {
    fn type_annotation_atom[Input]()(Input) -> TypeAnnotation
    where [Input: Stream<Token = char>]
    {
        choice((
            // Left-associative type application (Haskell style): a type
            // constructor or type variable head applied to atomic arguments,
            // so `Wrap Option Int` is `(Wrap Option) Int` and `f a` applies
            // the variable `f`. Declaration keywords cannot be heads. Each
            // argument is wrapped in `attempt` because `type_field_atom`
            // consumes a keyword before rejecting it.
            attempt((
                qualified_upper().or(raw_identifier().then(|name| {
                    if matches!(name.as_str(), "in" | "data" | "type" | "class" | "instance" | "where" | "deriving") {
                        combine::unexpected("type constructor")
                            .map(|()| String::new())
                            .right()
                    } else {
                        combine::value(name).left()
                    }
                })).skip(spaces()),
                many1(attempt(type_field_atom().skip(spaces())))
            ).map(|(name, args)| {
                if starts_with_uppercase(&name) {
                    TypeAnnotation::App(name, args)
                } else {
                    TypeAnnotation::VarApp(name, args)
                }
            })),
            type_field_atom(),
        ))
    }
}

// Parse a constructor payload field: a type variable, a bare type name, or a
// parenthesised type. Applications must be parenthesised: Cons a (List a)
parser! {
    fn type_field_atom[Input]()(Input) -> TypeAnnotation
    where [Input: Stream<Token = char>]
    {
        choice((
            // Parenthesized type annotation
            attempt(between(
                token('(').skip(spaces()),
                token(')').skip(spaces()),
                nested(type_annotation())
            )),
            // Unit type: ()
            attempt(token('(').skip(spaces()).skip(token(')')))
                .skip(spaces())
                .map(|_| TypeAnnotation::Concrete("()".to_string())),
            // Qualified type name: M.T
            qualified_upper().map(TypeAnnotation::Concrete),
            // Simple identifier: Int, Bool, a, b
            raw_identifier().then(|name| {
                // Reject declaration keywords that delimit a containing parser.
                if matches!(name.as_str(), "in" | "data" | "type" | "class" | "instance" | "where" | "deriving") {
                    combine::unexpected("keyword").map(|()| TypeAnnotation::Var(String::new())).right()
                } else {
                    // Check if first character is uppercase to distinguish concrete types from type variables
                    let result = if starts_with_uppercase(&name) {
                        TypeAnnotation::Concrete(name)
                    } else {
                        TypeAnnotation::Var(name)
                    };
                    combine::value(result).left()
                }
            }),
        ))
    }
}

// Parse data type definitions: data Name a b = Constructor1 T1 T2 | Constructor2 T3 | ...
parser! {
    fn data_header[Input]()(Input) -> (String, Vec<String>, Vec<CtorSignature>)
    where [Input: Stream<Token = char>]
    {
        (
            string("data").skip(spaces()),
            raw_identifier().skip(spaces()),  // type name
            // Type parameters: lowercase identifiers
            many(attempt((
                combine::parser::char::lower(),
                many::<String, _, _>(alpha_num().or(token('_')))
            ).map(|(first, rest)| format!("{first}{rest}"))
             .skip(combine::not_followed_by(alpha_num().or(token('_'))))
             .skip(spaces()))),
            token('=').skip(spaces()),
            // First constructor (without |)
            (
                // Constructor name (must start with uppercase)
                (
                    combine::parser::char::upper(),
                    many::<String, _, _>(alpha_num().or(token('_')))
                ).map(|(first, rest)| format!("{first}{rest}"))
                 .skip(combine::not_followed_by(alpha_num().or(token('_'))))
                 .skip(spaces()),
                // Constructor argument types (atomic; applications need parens)
                many(attempt(type_field_atom().skip(spaces())))
            ),
            // Additional constructors (each starting with |)
            many(attempt((
                token('|').skip(spaces()),
                (
                    combine::parser::char::upper(),
                    many::<String, _, _>(alpha_num().or(token('_')))
                ).map(|(first, rest)| format!("{first}{rest}"))
                 .skip(combine::not_followed_by(alpha_num().or(token('_'))))
                 .skip(spaces()),
                many(attempt(type_field_atom().skip(spaces())))
            ))),
        )
            .map(|tuple: (_, String, Vec<String>, _, CtorSignature, Vec<AdditionalCtor>)| {
                let (_, name, type_params, _, first_ctor, additional_ctors) = tuple;
                // Combine first constructor with additional constructors
                let mut constructors = vec![first_ctor];
                for (_, ctor_name, ctor_types) in additional_ctors {
                    constructors.push((ctor_name, ctor_types));
                }

                (name, type_params, constructors)
            })
    }
}

parser! {
    fn type_def_expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        (
            data_header(),
            string("in").skip(spaces()),
            expr(),
        )
            .map(|((name, type_params, constructors), _, body)| Expr::TypeDef {
                name,
                type_params,
                constructors,
                body: Box::new(body),
            })
    }
}

parser! {
    fn let_expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        (
            string("let").skip(spaces()),
            binder_name().skip(spaces()),
            optional(
                token(':').skip(spaces())
                    .with(type_annotation().skip(spaces()))
            ),
            token('=').skip(spaces()),
            expr().skip(spaces()),
            string("in").skip(spaces()),
            expr(),
        )
            .map(|(_, name, ty_ann, _, value, _, body)| {
                Expr::Let(name, ty_ann, Box::new(value), Box::new(body))
            })
    }
}

parser! {
    fn if_expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        (
            string("if").skip(spaces()),
            expr().skip(spaces()),
            string("then").skip(spaces()),
            expr().skip(spaces()),
            string("else").skip(spaces()),
            expr(),
        )
            .map(|(_, cond, _, then_branch, _, else_branch)| {
                Expr::If(
                    Box::new(cond),
                    Box::new(then_branch),
                    Box::new(else_branch),
                )
            })
    }
}

parser! {
    fn pattern[Input]()(Input) -> Pattern
    where [Input: Stream<Token = char>]
    {
        choice((
            // Record pattern: { field1: pattern1, field2: pattern2, ... }
            attempt(between(
                token('{').skip(spaces()),
                token('}'),
                combine::sep_by(
                    (
                        identifier().skip(spaces()),
                        token(':').skip(spaces()),
                        nested(pattern()).skip(spaces())
                    ).map(|(name, _, pat)| (name, pat)),
                    token(',').skip(spaces())
                )
            ).map(Pattern::Record)),
            // Tuple pattern: (p1, p2, ...), one nesting level
            attempt(between(
                token('(').skip(spaces()),
                token(')'),
                nested((
                    optional(pattern().skip(spaces())),
                    many(token(',').skip(spaces()).with(pattern().skip(spaces()))),
                )
                    .map(|(first_opt, rest): (Option<Pattern>, Vec<Pattern>)| {
                        match first_opt {
                            None => {
                                // Empty tuple pattern: ()
                                Pattern::Tuple(vec![])
                            }
                            Some(first) => {
                                // Tuple with elements: (p1, p2, ...)
                                // Note: Unlike expressions where (e) is parenthesized, in patterns
                                // we always create a tuple even for single elements like (p)
                                // This is consistent with pattern matching semantics
                                let mut patterns = vec![first];
                                patterns.extend(rest);
                                Pattern::Tuple(patterns)
                            }
                        }
                    })),
            )),
            // Wildcard pattern: _
            attempt(token('_').skip(combine::not_followed_by(alpha_num().or(token('_')))).map(|_| Pattern::Wildcard)),
            // Boolean literal pattern: true, false
            attempt(string("true").skip(combine::not_followed_by(alpha_num())).map(|_| Pattern::Literal(Literal::Bool(true)))),
            attempt(string("false").skip(combine::not_followed_by(alpha_num())).map(|_| Pattern::Literal(Literal::Bool(false)))),
            // Character literal pattern: 'a', '\n', etc.
            attempt(
                between(
                    token('\''),
                    token('\''),
                    choice((
                        attempt(token('\\').with(choice((
                            token('n').map(|_| '\n'),
                            token('t').map(|_| '\t'),
                            token('r').map(|_| '\r'),
                            token('\\').map(|_| '\\'),
                            token('\'').map(|_| '\''),
                            token('"').map(|_| '"'),
                        )))),
                        combine::satisfy(|c: char| c != '\'' && c != '\\'),
                    )),
                )
                .map(|c| Pattern::Literal(Literal::Char(c)))
            ),
            // Integer literal pattern: 0, 1, 42, -10
            attempt({
                // Parse integer literal in pattern
                let number = many1(combine::parser::char::digit()).and_then(|s: String| {
                    s.parse::<i64>()
                        .map_err(|_| StreamErrorFor::<Input>::unexpected_static_message("integer overflow"))
                });
                (optional(token('-')), number)
                    .map(|(sign, n)| {
                        let value = if sign.is_some() { -n } else { n };
                        Pattern::Literal(Literal::Int(value))
                    })
            }),
            // Constructor pattern: Some x, Cons head tail, None, M.Cons x xs
            attempt((
                qualified_upper().or(constructor_name()).skip(spaces()),
                many(attempt(pattern_atom().skip(spaces())))
            ).map(|(name, patterns)| Pattern::Constructor(name, patterns))),
            // Variable pattern: x, n, acc (any identifier)
            identifier().map(Pattern::Var),
        ))
    }
}

// Parse atomic patterns for use in constructor patterns
// This prevents infinite recursion by not allowing full pattern expressions
parser! {
    fn pattern_atom[Input]()(Input) -> Pattern
    where [Input: Stream<Token = char>]
    {
        choice((
            // Wildcard
            attempt(token('_').skip(combine::not_followed_by(alpha_num().or(token('_')))).map(|_| Pattern::Wildcard)),
            // Boolean literals
            attempt(string("true").skip(combine::not_followed_by(alpha_num())).map(|_| Pattern::Literal(Literal::Bool(true)))),
            attempt(string("false").skip(combine::not_followed_by(alpha_num())).map(|_| Pattern::Literal(Literal::Bool(false)))),
            // Character literals
            attempt(
                between(
                    token('\''),
                    token('\''),
                    choice((
                        attempt(token('\\').with(choice((
                            token('n').map(|_| '\n'),
                            token('t').map(|_| '\t'),
                            token('r').map(|_| '\r'),
                            token('\\').map(|_| '\\'),
                            token('\'').map(|_| '\''),
                            token('"').map(|_| '"'),
                        )))),
                        combine::satisfy(|c: char| c != '\'' && c != '\\'),
                    )),
                )
                .map(|c| Pattern::Literal(Literal::Char(c)))
            ),
            // Integer literals
            attempt({
                let number = many1(combine::parser::char::digit()).and_then(|s: String| {
                    s.parse::<i64>()
                        .map_err(|_| StreamErrorFor::<Input>::unexpected_static_message("integer overflow"))
                });
                (optional(token('-')), number)
                    .map(|(sign, n)| {
                        let value = if sign.is_some() { -n } else { n };
                        Pattern::Literal(Literal::Int(value))
                    })
            }),
            // Parenthesized pattern or tuple pattern (one nesting level)
            attempt(between(
                token('(').skip(spaces()),
                token(')'),
                nested((
                    optional(pattern().skip(spaces())),
                    many(token(',').skip(spaces()).with(pattern().skip(spaces()))),
                )
                    .map(|(first_opt, rest): (Option<Pattern>, Vec<Pattern>)| {
                        match first_opt {
                            None => Pattern::Tuple(vec![]),
                            Some(first) => {
                                if rest.is_empty() {
                                    // Single element without comma: just return the pattern (parenthesized)
                                    first
                                } else {
                                    // Multiple elements: create tuple
                                    let mut patterns = vec![first];
                                    patterns.extend(rest);
                                    Pattern::Tuple(patterns)
                                }
                            }
                        }
                    })),
            )),
            // Nested constructor pattern (without arguments for simplicity in atoms)
            attempt(
                qualified_upper()
                    .or(constructor_name())
                    .map(|name| Pattern::Constructor(name, vec![])),
            ),
            // Variable
            identifier().map(Pattern::Var),
        ))
    }
}

parser! {
    fn match_expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        (
            string("match").skip(spaces()),
            expr().skip(spaces()),
            string("with").skip(spaces()),
            // Parse arms: many1 of (| pattern -> expr)
            many1((
                token('|').skip(spaces()),
                pattern().skip(spaces()),
                string("->").skip(spaces()),
                expr().skip(spaces()),
            ))
        )
            .map(|(_, scrutinee, _, arms): (_, Expr, _, Vec<(char, Pattern, _, Expr)>)| {
                let parsed_arms: Vec<(Pattern, Expr)> = arms
                    .into_iter()
                    .map(|(_, pat, _, result)| (pat, result))
                    .collect();
                Expr::Match(Box::new(scrutinee), parsed_arms)
            })
    }
}

/// One statement of a `do` block, before desugaring.
enum DoStmt {
    /// `x <- e`
    Bind(String, Expr),
    /// `let x [: ty] = e`
    Let(String, Option<TypeAnnotation>, Expr),
    /// A bare expression `e`.
    Expr(Expr),
}

/// Build `bind monadic (fun binder -> rest)`.
fn bind_call(monadic: Expr, binder: String, rest: Expr) -> Expr {
    Expr::App(
        Box::new(Expr::App(
            Box::new(Expr::Var("bind".to_string())),
            Box::new(monadic),
        )),
        Box::new(Expr::Fun(binder, None, Box::new(rest))),
    )
}

/// Desugar `do` statements right-to-left into `bind` applications and
/// `Expr::Let`. A bare statement binds the name `_`, which surface code
/// cannot write, so it cannot be captured.
///
/// # Errors
///
/// Returns a static message when the block is empty or does not end with
/// an expression statement.
fn desugar_do(stmts: Vec<DoStmt>) -> Result<Expr, &'static str> {
    let mut rev = stmts.into_iter().rev();
    let mut acc = match rev.next() {
        None => return Err("empty do block"),
        Some(DoStmt::Expr(last)) => last,
        Some(_) => return Err("do block must end with an expression"),
    };
    for stmt in rev {
        acc = match stmt {
            DoStmt::Bind(name, value) => bind_call(value, name, acc),
            DoStmt::Let(name, ty_ann, value) => {
                Expr::Let(name, ty_ann, Box::new(value), Box::new(acc))
            }
            DoStmt::Expr(value) => bind_call(value, "_".to_string(), acc),
        };
    }
    Ok(acc)
}

// A `do` statement: `x <- e`, `let x [: ty] = e`, or `e`. The bind form is
// tried first, so `x <-1` inside a do block is a bind. A let statement
// must be followed by `;` or `}`, so `let x = e in body` falls through to
// an expression statement.
parser! {
    fn do_stmt[Input]()(Input) -> DoStmt
    where [Input: Stream<Token = char>]
    {
        choice((
            attempt((identifier().skip(spaces()), string("<-").skip(spaces())))
                .and(expr().skip(spaces()))
                .map(|((name, _), value)| DoStmt::Bind(name, value)),
            attempt(
                (
                    string("let").skip(spaces()),
                    identifier().skip(spaces()),
                    optional(token(':').skip(spaces()).with(type_annotation().skip(spaces()))),
                    token('=').skip(spaces()),
                    expr().skip(spaces()),
                )
                    .skip(combine::parser::combinator::look_ahead(token(';').or(token('}')))),
            )
            .map(|(_, name, ty_ann, _, value)| DoStmt::Let(name, ty_ann, value)),
            expr().skip(spaces()).map(DoStmt::Expr),
        ))
    }
}

// do { stmt; stmt; ... expr } with an optional trailing `;`.
parser! {
    fn do_expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        string("do")
            .skip(combine::not_followed_by(alpha_num().or(token('_'))))
            .skip(spaces())
            .with(between(
                token('{').skip(spaces()),
                token('}'),
                combine::sep_end_by::<Vec<DoStmt>, _, _, _>(do_stmt(), token(';').skip(spaces())),
            ))
            .and_then(|stmts: Vec<DoStmt>| {
                desugar_do(stmts).map_err(StreamErrorFor::<Input>::unexpected_static_message)
            })
    }
}

/// Open one nesting level around `inner`.
///
/// Expressions, patterns, type expressions and block comments all open
/// their levels through this combinator, so they share one budget. Wrap
/// only parsers that run after the construct's opening token was consumed:
/// a refusal is sticky even when `inner` would not have matched. When
/// [`crate::depth::MAX_PARSE_NESTING`] levels are already open this
/// fails without parsing; the refusal stays recorded in the parse state,
/// and the public entry points report it whatever the combinator result.
fn nested<Input, P>(mut inner: P) -> impl Parser<Input, Output = P::Output>
where
    Input: Stream<Token = char>,
    Input::Error: ParseError<Input::Token, Input::Range, Input::Position>,
    P: Parser<Input>,
{
    parser(move |input: &mut Input| {
        if !enter_nesting() {
            let error = Input::Error::empty(input.position());
            return Err(Commit::Peek(error.into()));
        }
        let result = inner.parse_stream(input).into_result();
        leave_nesting();
        result
    })
}

parser! {
    fn primary[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        nested(choice((
            attempt(type_def_expr()),  // Try type def before type alias
            attempt(type_alias_expr()),
            attempt(let_expr()),
            attempt(if_expr()),
            attempt(match_expr()),
            attempt(rec_expr()),
            attempt(fun_expr()),
            attempt(do_expr()),
            attempt(atom()),
        )))
    }
}

parser! {
    fn proj_expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        (
            primary().skip(spaces()),
            // Parse tuple projections and field accesses
            many(attempt((
                token('.'),
                combine::parser::combinator::not_followed_by(token('.')),
            ).with(choice((
                // Try to parse a number first (tuple projection)
                attempt(many1(combine::parser::char::digit()).and_then(|s: String| {
                    s.parse::<usize>()
                        .map(ProjectionStep::Index)
                        .map_err(|_| StreamErrorFor::<Input>::unexpected_static_message("index overflow"))
                })),
                // Otherwise parse an identifier (field access)
                identifier().map(ProjectionStep::Field)
            )))))
        )
            .map(|(base, projs): (Expr, Vec<ProjectionStep>)| {
                projs.into_iter()
                    .fold(base, |expr, step| match step {
                        ProjectionStep::Index(index) => Expr::TupleProj(Box::new(expr), index),
                        ProjectionStep::Field(field) => Expr::FieldAccess(Box::new(expr), field),
                    })
            })
    }
}

parser! {
    fn app_expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        (proj_expr().skip(spaces()), many(proj_expr().skip(spaces())))
            .map(|(func, args): (Expr, Vec<Expr>)| {
                // Special handling for constructor applications
                // If func is a constructor, combine it with all arguments
                if let Expr::Constructor(name, mut ctor_args) = func {
                    // If the constructor already has arguments (shouldn't happen in our parser),
                    // extend them. Otherwise, just use the provided args.
                    if ctor_args.is_empty() {
                        Expr::Constructor(name, args)
                    } else {
                        ctor_args.extend(args);
                        Expr::Constructor(name, ctor_args)
                    }
                } else {
                    // Regular function application
                    args.into_iter()
                        .fold(func, |f, arg| Expr::App(Box::new(f), Box::new(arg)))
                }
            })
    }
}

// Infix-expression layer: a flat chain of application-level operands
// separated by infix operators. The chain is collected left to right and
// then resolved into a tree by `crate::fixity::resolve_infix`, using the
// table returned by `current_fixities()`. Built-in fixities: `*` `/` are
// infixl 7, `+` `-` are infixl 6, and comparisons are infix 4. User-defined
// and backtick operators default to infixl 9. A fixity conflict, such as
// `1 < 2 < 3` (non-associative operators chained together), is reported as
// a committed parse error.
parser! {
    fn infix_expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        (
            signed_operand(),
            many((
                infix_operator().skip(spaces()),
                signed_operand(),
            )),
        )
            .and_then(|(first, rest): (Operand, Vec<(InfixOp, Operand)>)| {
                resolve_chain(first, rest)
                    .or_else(tolerate)
                    .map_err(StreamErrorFor::<Input>::message_format)
            })
    }
}

// Top-level expression parser.
//
// Operator precedence, from lowest to highest:
//   - comparisons (infix 4)
//   - `+` `-` (infixl 6)
//   - `*` `/` (infixl 7)
//   - user-defined and backtick operators (infixl 9 by default)
//   - function application
//   - projection
//   - atoms
//
// Examples: `1 + 2 * 3` parses as `1 + (2 * 3)`, and `f x + 1` parses as
// `(f x) + 1`.
parser! {
    fn expr[Input]()(Input) -> Expr
    where [Input: Stream<Token = char>]
    {
        // Top-level expression: delegates to the infix-chain layer.
        infix_expr()
    }
}

// Parse a lowercase type variable name (class parameter or context variable).
// Reserved keywords are rejected exactly as in `identifier()`.
parser! {
    fn type_var_name[Input]()(Input) -> String
    where [Input: Stream<Token = char>]
    {
        (
            combine::parser::char::lower(),
            many::<String, _, _>(alpha_num().or(token('_'))),
        )
            .map(|(first, rest): (char, String)| format!("{first}{rest}"))
            .skip(combine::not_followed_by(alpha_num().or(token('_'))))
            .then(|name: String| {
                if KEYWORDS.contains(&name.as_str()) {
                    combine::unexpected("keyword")
                        .map(move |()| name.clone())
                        .right()
                } else {
                    combine::value(name).left()
                }
            })
    }
}

// Parse a single-parameter type class declaration with an optional
// superclass context (same syntax as an instance context):
// class [ctx =>] Name param where { method : type; ... };
parser! {
    fn class_decl[Input]()(Input) -> Decl
    where [Input: Stream<Token = char>]
    {
        (
            string("class")
                .skip(combine::not_followed_by(alpha_num().or(token('_'))))
                .skip(spaces()),
            optional(instance_context()),
            constructor_name().skip(spaces()),
            type_var_name().skip(spaces()),
            string("where").skip(spaces()),
            between(
                token('{').skip(spaces()),
                token('}').skip(spaces()),
                combine::sep_end_by::<Vec<(String, TypeAnnotation)>, _, _, _>(
                    (
                        binder_name().skip(spaces()),
                        token(':').skip(spaces()),
                        type_annotation().skip(spaces()),
                    )
                        .map(|(name, _, ty)| (name, ty)),
                    token(';').skip(spaces()),
                ),
            ),
            token(';').skip(spaces()),
        )
            .map(|(_, context, name, param, _, methods, _)| Decl::Class {
                name,
                param,
                superclasses: context.unwrap_or_default(),
                methods,
                doc: None,
            })
    }
}

// Parse one instance-context constraint: ClassName typeVar
parser! {
    fn class_constraint[Input]()(Input) -> (String, String)
    where [Input: Stream<Token = char>]
    {
        (
            qualified_upper().or(constructor_name()).skip(spaces()),
            type_var_name().skip(spaces()),
        )
    }
}

// Parse an instance context followed by `=>`: `C a =>` or `(C a, D b) =>`.
// Wrapped in `attempt` so a header without a context backtracks cleanly.
parser! {
    fn instance_context[Input]()(Input) -> Vec<(String, String)>
    where [Input: Stream<Token = char>]
    {
        attempt(
            choice((
                between(
                    token('(').skip(spaces()),
                    token(')').skip(spaces()),
                    combine::sep_by1::<Vec<(String, String)>, _, _, _>(
                        class_constraint(),
                        token(',').skip(spaces()),
                    ),
                ),
                class_constraint().map(|constraint| vec![constraint]),
            ))
            .skip(string("=>"))
            .skip(spaces()),
        )
    }
}

// Parse a type class instance declaration; the head is one atomic type and
// its shape is validated by the typechecker (M2.2b), not here:
// instance [context =>] ClassName head where { method = expr; ... };
parser! {
    fn instance_decl[Input]()(Input) -> Decl
    where [Input: Stream<Token = char>]
    {
        (
            string("instance")
                .skip(combine::not_followed_by(alpha_num().or(token('_'))))
                .skip(spaces()),
            optional(instance_context()),
            qualified_upper().or(constructor_name()).skip(spaces()),
            type_field_atom().skip(spaces()),
            string("where").skip(spaces()),
            between(
                token('{').skip(spaces()),
                token('}').skip(spaces()),
                combine::sep_end_by::<Vec<(String, Expr)>, _, _, _>(
                    (
                        binder_name().skip(spaces()),
                        token('=').skip(spaces()),
                        expr().skip(spaces()),
                    )
                        .map(|(name, _, value)| (name, value)),
                    token(';').skip(spaces()),
                ),
            ),
            token(';').skip(spaces()),
        )
            .map(|(_, context, class, head, _, methods, _)| Decl::Instance {
                class,
                context: context.unwrap_or_default(),
                head,
                methods,
                doc: None,
            })
    }
}

parser! {
    pub fn program[Input]()(Input) -> Program
    where [Input: Stream<Token = char>]
    {
        (
            spaces(),
            optional(module_header()),
            many::<Vec<Decl>, _, _>(import_decl()),
            many::<Vec<Decl>, _, _>(attempt(choice((
                (
                    string("let").skip(spaces()),
                    binder_name().skip(spaces()),
                    optional(
                        token(':').skip(spaces())
                            .with(type_annotation().skip(spaces()))
                    ),
                    token('=').skip(spaces()),
                    expr().skip(spaces()),
                    token(';').skip(spaces()),
                )
                    .map(|(_, name, ty_ann, _, value, _)| Decl::Let {
                        name,
                        ty_ann,
                        value,
                        doc: None,
                    }),
                (data_header(), deriving_clause()).skip(token(';').skip(spaces())).map(|((name, type_params, constructors), deriving)| {
                    Decl::Data {
                        name,
                        type_params,
                        constructors,
                        deriving,
                        doc: None,
                    }
                }),
                type_header().skip(token(';').skip(spaces())).map(|(name, ty_expr)| Decl::TypeAlias {
                    name,
                    ty_expr,
                    doc: None,
                }),
                class_decl(),
                attempt(instance_decl()),
                fixity_decl(),
            )))),
            optional(expr()).skip(spaces())
        )
            .map(|((), header, imports, decls, body)| Program {
                decls: header.into_iter().chain(imports).chain(decls).collect(),
                body,
                ..Program::default()
            })
    }
}

/// Parse a string into a program, applying its own top-level fixity
/// declarations to the whole program.
///
/// # Errors
///
/// Returns an error if:
/// - The input contains invalid syntax
/// - There is unexpected input after a valid expression
/// - An operator is declared twice, or an infix chain or section violates the
///   declared fixities
pub fn parse_program(input: &str) -> Result<Program, String> {
    parse_program_with_fixities(input, &FixityTable::default()).map(|(program, _)| program)
}

/// Parse a program whose infix chains use `base` extended by the program's
/// own top-level fixity declarations (which win), and return the program with
/// that combined table.
///
/// Declarations apply to the whole program, including uses before them: a
/// lenient first pass collects them, and a strict second pass re-parses with
/// the combined table unless that table is empty and the first pass
/// suppressed nothing.
///
/// # Errors
///
/// Returns the same errors as [`parse_program`].
pub fn parse_program_with_fixities(
    input: &str,
    base: &FixityTable,
) -> Result<(Program, FixityTable), String> {
    let (first, suppressed) =
        with_parse_state(FixityTable::default(), true, || parse_with_installed(input));
    let first = first?;
    let mut table = base.clone();
    table.extend_from(&declared_fixities(&first)?);
    if table.is_empty() && !suppressed {
        return Ok((first, table));
    }
    let (second, _) = with_parse_state(table.clone(), false, || parse_with_installed(input));
    Ok((second?, table))
}

/// The fixities declared by the top-level fixity declarations of `program`.
///
/// # Errors
///
/// Returns an error if an operator is declared more than once.
fn declared_fixities(program: &Program) -> Result<FixityTable, String> {
    let mut table = FixityTable::default();
    for decl in &program.decls {
        if let Decl::Fixity { assoc, prec, ops } = decl {
            for op in ops {
                let fixity = Fixity {
                    assoc: *assoc,
                    prec: *prec,
                };
                if table.insert(op.clone(), fixity).is_some() {
                    return Err(format!(
                        "Parse error: duplicate fixity declaration for {op}"
                    ));
                }
            }
        }
    }
    Ok(table)
}

/// Parse `input` in a single lenient pass with an empty fixity table.
///
/// The header, the imports and the names of the top-level declarations are
/// exact, even when the file uses operators whose fixities come from its
/// imports; only the grouping of user-operator chains inside expressions may
/// differ from the final parse. The module loader uses this outline to find
/// the imports and the module's own names before it knows the imported
/// fixities.
///
/// # Errors
///
/// Returns an error for invalid syntax or unexpected trailing input.
pub fn parse_outline(input: &str) -> Result<Program, String> {
    let (program, _) =
        with_parse_state(FixityTable::default(), true, || parse_with_installed(input));
    program
}

/// Run the program parser with the currently installed fixity state.
///
/// # Errors
///
/// Returns an error for invalid syntax or unexpected trailing input.
fn parse_with_installed(input: &str) -> Result<Program, String> {
    let parsed = parse_unchecked(input);
    if nesting_exceeded() {
        return Err(nesting_error());
    }
    if depth_exceeded() {
        return Err(depth_error());
    }
    check_program_depth(parsed?)
}

/// Run the program parser with the currently installed fixity state,
/// without the depth checks of [`parse_with_installed`].
///
/// # Errors
///
/// Returns an error for invalid syntax or unexpected trailing input.
fn parse_unchecked(input: &str) -> Result<Program, String> {
    match program().easy_parse(input) {
        Ok((expr, rest)) => {
            if rest.is_empty() {
                Ok(expr)
            } else {
                Err(format!(
                    "Parse error: Unexpected input after expression: '{rest}'"
                ))
            }
        }
        Err(err) => Err(format!("Parse error: {err}")),
    }
}

/// Parse a string into an expression.
///
/// # Errors
///
/// Returns an error if:
/// - The input contains invalid syntax
/// - There is unexpected input after a valid expression
pub fn parse_expr(input: &str) -> Result<Expr, String> {
    let program = parse_program(input)?;
    if !program.decls.is_empty() {
        return Err("Expected a single expression, found declarations".to_string());
    }
    program
        .body
        .ok_or_else(|| "Expected an expression, found none".to_string())
}

#[cfg(test)]
mod tests {
    use super::parse_expr as parse;
    use super::*;

    /// `n` nested parentheses around `1`; parsing opens `n + 1` levels.
    fn nested_parens(n: usize) -> String {
        format!("{}1{}", "(".repeat(n), ")".repeat(n))
    }

    /// Parse `input` on a thread with a 256 MiB stack, like the front ends.
    fn parse_on_big_stack(input: String) -> Result<Expr, String> {
        std::thread::Builder::new()
            .stack_size(256 * 1024 * 1024)
            .spawn(move || parse(&input))
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn nesting_at_the_limit_parses() {
        let input = nested_parens(crate::depth::MAX_PARSE_NESTING - 1);
        assert_eq!(parse_on_big_stack(input), Ok(Expr::Int(1)));
    }

    #[test]
    fn nesting_past_the_limit_is_a_parse_error() {
        let input = nested_parens(crate::depth::MAX_PARSE_NESTING);
        assert_eq!(parse_on_big_stack(input), Err(nesting_error()));
    }

    #[test]
    fn over_long_infix_chain_is_a_depth_error() {
        let input = format!("1{}", " + 1".repeat(10_000));
        assert_eq!(parse_on_big_stack(input), Err(depth_error()));
    }

    #[test]
    fn over_long_string_literal_is_a_depth_error() {
        let input = format!("\"{}\"", "a".repeat(10_000));
        assert_eq!(parse_on_big_stack(input), Err(depth_error()));
    }

    #[test]
    fn huge_nesting_is_a_parse_error_not_an_abort() {
        assert_eq!(
            parse_on_big_stack(nested_parens(1_000_000)),
            Err(nesting_error())
        );
    }

    /// `n` nested block comments in front of `1`; each comment opens one level.
    fn nested_comments(n: usize) -> String {
        format!("{}{} 1", "{-".repeat(n), "-}".repeat(n))
    }

    #[test]
    fn nested_block_comments_under_the_limit_parse() {
        // 900 comment levels and no enclosing expression level stay under 1000.
        assert_eq!(parse_on_big_stack(nested_comments(900)), Ok(Expr::Int(1)));
    }

    #[test]
    fn nested_block_comments_past_the_limit_are_a_parse_error() {
        let input = nested_comments(crate::depth::MAX_PARSE_NESTING + 1);
        assert_eq!(parse_on_big_stack(input), Err(nesting_error()));
    }

    #[test]
    fn huge_block_comment_nesting_is_a_parse_error_not_an_abort() {
        assert_eq!(
            parse_on_big_stack(nested_comments(1_000_000)),
            Err(nesting_error())
        );
    }

    /// A parenthesised, a nested `Some`, a tuple and a record pattern, each
    /// nested `n` levels deep, inside a one-arm `match`.
    fn deep_pattern_matches(n: usize) -> [String; 4] {
        [
            format!("{}x{}", "(".repeat(n), ")".repeat(n)),
            format!("{}x{}", "Some (".repeat(n), ")".repeat(n)),
            format!("{}x{}", "(".repeat(n), ", y)".repeat(n)),
            format!("{}x{}", "{ a: ".repeat(n), " }".repeat(n)),
        ]
        .map(|pattern| format!("match 0 with | {pattern} -> 0"))
    }

    #[test]
    fn deep_patterns_under_the_limit_parse() {
        // 900 pattern levels plus the enclosing `match` level stay under 1000.
        for input in deep_pattern_matches(900) {
            let result = parse_on_big_stack(input);
            assert!(result.is_ok(), "{result:?}");
        }
    }

    #[test]
    fn deep_patterns_past_the_limit_are_a_parse_error() {
        for input in deep_pattern_matches(crate::depth::MAX_PARSE_NESTING + 1) {
            assert_eq!(parse_on_big_stack(input), Err(nesting_error()));
        }
    }

    #[test]
    fn huge_pattern_nesting_is_a_parse_error_not_an_abort() {
        for input in deep_pattern_matches(1_000_000) {
            assert_eq!(parse_on_big_stack(input), Err(nesting_error()));
        }
    }

    /// Parenthesised and arrow-chain types nested `n` levels deep, in a
    /// parameter annotation and in a `type` alias.
    fn deep_type_programs(n: usize) -> [String; 4] {
        let parens = format!("{}Int{}", "(".repeat(n), ")".repeat(n));
        let arrows = format!("{}Int", "Int -> ".repeat(n));
        [
            format!("fun (x : {parens}) -> x"),
            format!("fun (x : {arrows}) -> x"),
            format!("type T = {parens} in 1"),
            format!("type T = {arrows} in 1"),
        ]
    }

    #[test]
    fn deep_types_under_the_limit_parse() {
        // 900 type levels plus the enclosing `fun` or `type` level stay under 1000.
        for input in deep_type_programs(900) {
            let result = parse_on_big_stack(input);
            assert!(result.is_ok(), "{result:?}");
        }
    }

    #[test]
    fn deep_types_past_the_limit_are_a_parse_error() {
        for input in deep_type_programs(crate::depth::MAX_PARSE_NESTING + 1) {
            assert_eq!(parse_on_big_stack(input), Err(nesting_error()));
        }
    }

    #[test]
    fn huge_type_nesting_is_a_parse_error_not_an_abort() {
        for input in deep_type_programs(1_000_000) {
            assert_eq!(parse_on_big_stack(input), Err(nesting_error()));
        }
    }

    #[test]
    fn test_parse_expr_requires_an_expression() {
        assert!(parse("").is_err());
        assert!(parse("   ").is_err());
        assert!(parse("-- just a comment").is_err());
        assert_eq!(parse("0"), Ok(Expr::Int(0)));
    }

    /// `bind m (fun binder -> rest)` as the `do` desugar builds it.
    fn do_bind(monadic: Expr, binder: &str, rest: Expr) -> Expr {
        Expr::App(
            Box::new(Expr::App(
                Box::new(Expr::Var("bind".to_string())),
                Box::new(monadic),
            )),
            Box::new(Expr::Fun(binder.to_string(), None, Box::new(rest))),
        )
    }

    fn var(name: &str) -> Expr {
        Expr::Var(name.to_string())
    }

    #[test]
    fn test_do_bind_statement_desugars_to_bind() {
        let ret = Expr::App(Box::new(var("return")), Box::new(var("x")));
        assert_eq!(
            parse("do { x <- m; return x }"),
            Ok(do_bind(var("m"), "x", ret))
        );
    }

    #[test]
    fn test_do_expression_statement_binds_underscore() {
        assert_eq!(parse("do { m; n; }"), Ok(do_bind(var("m"), "_", var("n"))));
    }

    #[test]
    fn test_do_let_statement_desugars_to_let() {
        let body = Expr::App(Box::new(var("return")), Box::new(var("y")));
        let expected = Expr::Let(
            "y".to_string(),
            None,
            Box::new(Expr::Int(1)),
            Box::new(body),
        );
        assert_eq!(parse("do { let y = 1; return y; }"), Ok(expected));
        assert!(matches!(
            parse("do { let y : Int = 1; y }"),
            Ok(Expr::Let(_, Some(_), _, _))
        ));
    }

    #[test]
    fn test_do_let_in_is_an_expression_statement() {
        let body = Expr::App(Box::new(var("m")), Box::new(var("a")));
        let expected = Expr::Let(
            "a".to_string(),
            None,
            Box::new(Expr::Int(1)),
            Box::new(body),
        );
        assert_eq!(parse("do { let a = 1 in m a }"), Ok(expected));
    }

    #[test]
    fn test_do_nested_and_single_expression() {
        assert_eq!(parse("do { m }"), Ok(var("m")));
        assert_eq!(
            parse("do { x <- do { m }; x }"),
            Ok(do_bind(var("m"), "x", var("x")))
        );
    }

    #[test]
    fn test_do_block_is_a_bare_argument() {
        let expected = Expr::App(Box::new(var("f")), Box::new(var("m")));
        assert_eq!(parse("f do { m }"), Ok(expected));
    }

    #[test]
    fn test_do_arrow_without_space_is_a_bind() {
        assert_eq!(
            parse("do { x <-1; x }"),
            Ok(do_bind(Expr::Int(1), "x", var("x")))
        );
        assert!(parse("do { x <-1 }").is_err());
    }

    #[test]
    fn test_do_rejects_malformed_blocks() {
        assert!(parse("do {}").is_err());
        assert!(parse("do { x <- m }").is_err());
        assert!(parse("do { x <- m; }").is_err());
        assert!(parse("do { let y = 1 }").is_err());
        assert!(parse("let do = 1 in do").is_err());
    }

    #[test]
    fn test_arrow_outside_do_is_less_than_negative() {
        let expected = Expr::BinOp(BinOp::Lt, Box::new(var("x")), Box::new(Expr::Int(-1)));
        assert_eq!(parse("x <-1"), Ok(expected));
    }

    #[test]
    fn test_unterminated_block_comment_is_error() {
        let result = parse("{- unterminated");
        assert!(result.is_err());
    }

    #[test]
    fn test_nested_block_comment() {
        let result = parse("{- outer {- inner -} still outer -} 9");
        assert_eq!(result, Ok(Expr::Int(9)));
    }

    #[test]
    fn test_line_comments_around_expression() {
        let result = parse("-- leading comment\n42 -- trailing comment");
        assert_eq!(result, Ok(Expr::Int(42)));
    }

    #[test]
    fn test_parse_int() {
        assert_eq!(parse("42"), Ok(Expr::Int(42)));
        assert_eq!(parse("-10"), Ok(Expr::Int(-10)));
    }

    #[test]
    fn test_parse_bool() {
        assert_eq!(parse("true"), Ok(Expr::Bool(true)));
        assert_eq!(parse("false"), Ok(Expr::Bool(false)));
    }

    #[test]
    fn test_parse_var() {
        assert_eq!(parse("x"), Ok(Expr::Var("x".to_string())));
        assert_eq!(parse("foo_bar"), Ok(Expr::Var("foo_bar".to_string())));
    }

    #[test]
    fn test_parse_binop() {
        let expected = Expr::BinOp(BinOp::Add, Box::new(Expr::Int(1)), Box::new(Expr::Int(2)));
        assert_eq!(parse("1 + 2"), Ok(expected));
    }

    #[test]
    fn test_parse_let() {
        let expected = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(42)),
            Box::new(Expr::Var("x".to_string())),
        );
        assert_eq!(parse("let x = 42 in x"), Ok(expected));
    }

    #[test]
    fn test_parse_if() {
        let expected = Expr::If(
            Box::new(Expr::Bool(true)),
            Box::new(Expr::Int(1)),
            Box::new(Expr::Int(2)),
        );
        assert_eq!(parse("if true then 1 else 2"), Ok(expected));
    }

    #[test]
    fn test_parse_fun() {
        let expected = Expr::Fun("x".to_string(), None, Box::new(Expr::Var("x".to_string())));
        assert_eq!(parse("fun x -> x"), Ok(expected));
    }

    #[test]
    fn test_parse_app() {
        let expected = Expr::App(
            Box::new(Expr::Var("f".to_string())),
            Box::new(Expr::Int(42)),
        );
        assert_eq!(parse("f 42"), Ok(expected));
    }

    #[test]
    fn test_parse_complex() {
        // let double = fun x -> x + x in double 21
        let result = parse("let double = fun x -> x + x in double 21");
        assert!(result.is_ok());
    }

    // Test all arithmetic operators
    #[test]
    fn test_parse_subtraction() {
        let expected = Expr::BinOp(BinOp::Sub, Box::new(Expr::Int(10)), Box::new(Expr::Int(3)));
        assert_eq!(parse("10 - 3"), Ok(expected));
    }

    #[test]
    fn test_parse_multiplication() {
        let expected = Expr::BinOp(BinOp::Mul, Box::new(Expr::Int(4)), Box::new(Expr::Int(5)));
        assert_eq!(parse("4 * 5"), Ok(expected));
    }

    #[test]
    fn test_parse_division() {
        let expected = Expr::BinOp(BinOp::Div, Box::new(Expr::Int(10)), Box::new(Expr::Int(2)));
        assert_eq!(parse("10 / 2"), Ok(expected));
    }

    // Test all comparison operators
    #[test]
    fn test_parse_equality() {
        let expected = Expr::BinOp(BinOp::Eq, Box::new(Expr::Int(5)), Box::new(Expr::Int(5)));
        assert_eq!(parse("5 == 5"), Ok(expected));
    }

    #[test]
    fn test_parse_inequality() {
        let expected = Expr::BinOp(BinOp::Neq, Box::new(Expr::Int(5)), Box::new(Expr::Int(3)));
        assert_eq!(parse("5 != 3"), Ok(expected));
    }

    #[test]
    fn test_parse_less_than() {
        let expected = Expr::BinOp(BinOp::Lt, Box::new(Expr::Int(3)), Box::new(Expr::Int(5)));
        assert_eq!(parse("3 < 5"), Ok(expected));
    }

    #[test]
    fn test_parse_less_equal() {
        let expected = Expr::BinOp(BinOp::Le, Box::new(Expr::Int(3)), Box::new(Expr::Int(5)));
        assert_eq!(parse("3 <= 5"), Ok(expected));
    }

    #[test]
    fn test_parse_greater_than() {
        let expected = Expr::BinOp(BinOp::Gt, Box::new(Expr::Int(5)), Box::new(Expr::Int(3)));
        assert_eq!(parse("5 > 3"), Ok(expected));
    }

    #[test]
    fn test_parse_greater_equal() {
        let expected = Expr::BinOp(BinOp::Ge, Box::new(Expr::Int(5)), Box::new(Expr::Int(3)));
        assert_eq!(parse("5 >= 3"), Ok(expected));
    }

    // Test operator precedence
    #[test]
    fn test_precedence_mul_before_add() {
        // 1 + 2 * 3 should parse as 1 + (2 * 3)
        let expected = Expr::BinOp(
            BinOp::Add,
            Box::new(Expr::Int(1)),
            Box::new(Expr::BinOp(
                BinOp::Mul,
                Box::new(Expr::Int(2)),
                Box::new(Expr::Int(3)),
            )),
        );
        assert_eq!(parse("1 + 2 * 3"), Ok(expected));
    }

    #[test]
    fn test_precedence_div_before_sub() {
        // 10 - 6 / 2 should parse as 10 - (6 / 2)
        let expected = Expr::BinOp(
            BinOp::Sub,
            Box::new(Expr::Int(10)),
            Box::new(Expr::BinOp(
                BinOp::Div,
                Box::new(Expr::Int(6)),
                Box::new(Expr::Int(2)),
            )),
        );
        assert_eq!(parse("10 - 6 / 2"), Ok(expected));
    }

    #[test]
    fn test_precedence_with_comparison() {
        // 1 + 2 == 3 should parse as (1 + 2) == 3
        let expected = Expr::BinOp(
            BinOp::Eq,
            Box::new(Expr::BinOp(
                BinOp::Add,
                Box::new(Expr::Int(1)),
                Box::new(Expr::Int(2)),
            )),
            Box::new(Expr::Int(3)),
        );
        assert_eq!(parse("1 + 2 == 3"), Ok(expected));
    }

    // Test parentheses for grouping
    #[test]
    fn test_parentheses_override_precedence() {
        // (1 + 2) * 3
        let expected = Expr::BinOp(
            BinOp::Mul,
            Box::new(Expr::BinOp(
                BinOp::Add,
                Box::new(Expr::Int(1)),
                Box::new(Expr::Int(2)),
            )),
            Box::new(Expr::Int(3)),
        );
        assert_eq!(parse("(1 + 2) * 3"), Ok(expected));
    }

    #[test]
    fn test_nested_parentheses() {
        // ((1 + 2) * 3)
        let result = parse("((1 + 2) * 3)");
        assert!(result.is_ok());
    }

    // Test negative numbers
    #[test]
    fn test_negative_number() {
        assert_eq!(parse("-42"), Ok(Expr::Int(-42)));
    }

    #[test]
    fn test_negative_in_expr() {
        let expected = Expr::BinOp(BinOp::Add, Box::new(Expr::Int(-5)), Box::new(Expr::Int(10)));
        assert_eq!(parse("-5 + 10"), Ok(expected));
    }

    // Test whitespace handling
    #[test]
    fn test_whitespace_around_operators() {
        assert_eq!(parse("1+2"), parse("1 + 2"));
        assert_eq!(parse("  1  +  2  "), parse("1 + 2"));
    }

    #[test]
    fn test_whitespace_in_let() {
        let result1 = parse("let x = 42 in x");
        let result2 = parse("let  x  =  42  in  x");
        assert_eq!(result1, result2);
    }

    #[test]
    fn test_whitespace_in_if() {
        let result1 = parse("if true then 1 else 2");
        let result2 = parse("if  true  then  1  else  2");
        assert_eq!(result1, result2);
    }

    // Test function application
    #[test]
    fn test_multiple_app() {
        // f x y should parse as (f x) y
        let expected = Expr::App(
            Box::new(Expr::App(
                Box::new(Expr::Var("f".to_string())),
                Box::new(Expr::Var("x".to_string())),
            )),
            Box::new(Expr::Var("y".to_string())),
        );
        assert_eq!(parse("f x y"), Ok(expected));
    }

    #[test]
    fn test_app_with_int() {
        let expected = Expr::App(
            Box::new(Expr::Var("inc".to_string())),
            Box::new(Expr::Int(42)),
        );
        assert_eq!(parse("inc 42"), Ok(expected));
    }

    // Test nested functions
    #[test]
    fn test_curried_function() {
        // fun x -> fun y -> x + y
        let result = parse("fun x -> fun y -> x + y");
        assert!(result.is_ok());
        if let Ok(Expr::Fun(_, _, body)) = result {
            assert!(matches!(*body, Expr::Fun(_, _, _)));
        }
    }

    #[test]
    fn test_nested_let() {
        // let x = 1 in let y = 2 in x + y
        let result = parse("let x = 1 in let y = 2 in x + y");
        assert!(result.is_ok());
    }

    // Test keyword rejection
    #[test]
    fn test_keyword_let_rejected() {
        let result = parse("let");
        assert!(result.is_err());
    }

    #[test]
    fn test_keyword_in_rejected() {
        let result = parse("in");
        assert!(result.is_err());
    }

    #[test]
    fn test_keyword_if_rejected() {
        let result = parse("if");
        assert!(result.is_err());
    }

    #[test]
    fn test_keyword_then_rejected() {
        let result = parse("then");
        assert!(result.is_err());
    }

    #[test]
    fn test_keyword_else_rejected() {
        let result = parse("else");
        assert!(result.is_err());
    }

    #[test]
    fn test_keyword_fun_rejected() {
        let result = parse("fun");
        assert!(result.is_err());
    }

    // Test sequential let bindings
    #[test]
    fn test_parse_seq_single() {
        let result = parse_program("let x = 42; x");
        assert!(result.is_ok());
        if let Ok(Program { decls, body, .. }) = result {
            assert_eq!(decls.len(), 1);
            assert!(matches!(
                &decls[0],
                Decl::Let { name, value: Expr::Int(42), .. } if name == "x"
            ));
            assert_eq!(body, Some(Expr::Var("x".to_string())));
        } else {
            panic!("Expected Program");
        }
    }

    #[test]
    fn test_parse_seq_multiple() {
        let result = parse_program("let x = 42; let y = 10; x + y");
        assert!(result.is_ok());
        if let Ok(Program { decls, body, .. }) = result {
            assert_eq!(decls.len(), 2);
            assert!(matches!(&decls[0], Decl::Let { name, .. } if name == "x"));
            assert!(matches!(&decls[1], Decl::Let { name, .. } if name == "y"));
            assert!(matches!(body, Some(Expr::BinOp(_, _, _))));
        } else {
            panic!("Expected Program");
        }
    }

    #[test]
    fn test_parse_seq_with_functions() {
        let result = parse_program("let double = fun x -> x * 2; double 21");
        assert!(result.is_ok());
        if let Ok(Program { decls, body, .. }) = result {
            assert_eq!(decls.len(), 1);
            assert!(matches!(
                &decls[0],
                Decl::Let { name, value: Expr::Fun(_, _, _), .. } if name == "double"
            ));
            assert!(matches!(body, Some(Expr::App(_, _))));
        } else {
            panic!("Expected Program");
        }
    }

    // Test variable names with underscores
    #[test]
    fn test_var_with_underscore() {
        assert_eq!(parse("foo_bar"), Ok(Expr::Var("foo_bar".to_string())));
    }

    #[test]
    fn test_var_with_numbers() {
        assert_eq!(parse("x1"), Ok(Expr::Var("x1".to_string())));
        assert_eq!(parse("test123"), Ok(Expr::Var("test123".to_string())));
    }

    // Test error cases
    #[test]
    fn test_parse_error_incomplete_let() {
        let result = parse("let x = 42");
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_error_incomplete_if() {
        let result = parse("if true then 1");
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_error_incomplete_fun() {
        let result = parse("fun x");
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_error_missing_arrow() {
        let result = parse("fun x x");
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_error_unexpected_input() {
        // Parser will interpret "42 extra" as application: "(42 extra)"
        // which is semantically wrong but syntactically valid
        // So let's test with something that's truly unexpected after a complete expression
        let result = parse("42 +");
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_error_unmatched_paren() {
        let result = parse("(1 + 2");
        assert!(result.is_err());
    }

    // Test complex realistic expressions
    #[test]
    fn test_factorial_like() {
        let result = parse("let f = fun n -> if n == 0 then 1 else n * f (n - 1) in f 5");
        assert!(result.is_ok());
    }

    #[test]
    fn test_currying_example() {
        let result = parse("let add = fun x -> fun y -> x + y in let add5 = add 5 in add5 10");
        assert!(result.is_ok());
    }

    #[test]
    fn test_comparison_in_if() {
        let result = parse("if 5 > 3 then 100 else 0");
        assert!(result.is_ok());
    }

    #[test]
    fn test_nested_if() {
        let result = parse("if true then if false then 1 else 2 else 3");
        assert!(result.is_ok());
    }

    #[test]
    fn test_boolean_comparison() {
        let result = parse("true == false");
        assert!(result.is_ok());
    }

    #[test]
    fn test_multiple_operations() {
        // 1 + 2 - 3 * 4 / 5
        let result = parse("1 + 2 - 3 * 4 / 5");
        assert!(result.is_ok());
    }

    // Test pattern matching
    #[test]
    fn test_parse_match_simple() {
        let result = parse("match x with | 0 -> 1 | n -> n");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            match expr {
                Expr::Match(_, arms) => {
                    assert_eq!(arms.len(), 2);
                }
                _ => panic!("Expected Match expression"),
            }
        }
    }

    #[test]
    fn test_parse_match_with_wildcard() {
        let result = parse("match x with | 0 -> 1 | _ -> 2");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_match_with_bool() {
        let result = parse("match x with | true -> 1 | false -> 0");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_match_multiple_arms() {
        let result = parse("match n with | 0 -> 1 | 1 -> 1 | 2 -> 2 | n -> n");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_match_nested_expr() {
        let result = parse("match n with | 0 -> 1 | n -> n * 2");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_match_in_function() {
        let result = parse("fun n -> match n with | 0 -> 1 | n -> n");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_match_negative_literal() {
        let result = parse("match n with | -1 -> 0 | 0 -> 1 | n -> n");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_error_match_without_arms() {
        let result = parse("match x with");
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_error_match_without_with() {
        let result = parse("match x | 0 -> 1");
        assert!(result.is_err());
    }

    // Test tuple parsing
    #[test]
    fn test_parse_tuple_empty() {
        let result = parse("()");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            assert_eq!(expr, Expr::Tuple(vec![]));
        }
    }

    #[test]
    fn test_parse_tuple_two_elements() {
        let result = parse("(1, 2)");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            assert_eq!(expr, Expr::Tuple(vec![Expr::Int(1), Expr::Int(2)]));
        }
    }

    #[test]
    fn test_parse_tuple_three_elements() {
        let result = parse("(1, 2, 3)");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            assert_eq!(
                expr,
                Expr::Tuple(vec![Expr::Int(1), Expr::Int(2), Expr::Int(3)])
            );
        }
    }

    #[test]
    fn test_parse_tuple_mixed_types() {
        let result = parse("(42, true, x)");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            assert_eq!(
                expr,
                Expr::Tuple(vec![
                    Expr::Int(42),
                    Expr::Bool(true),
                    Expr::Var("x".to_string())
                ])
            );
        }
    }

    #[test]
    fn test_parse_tuple_nested() {
        let result = parse("((1, 2), (3, 4))");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            assert_eq!(
                expr,
                Expr::Tuple(vec![
                    Expr::Tuple(vec![Expr::Int(1), Expr::Int(2)]),
                    Expr::Tuple(vec![Expr::Int(3), Expr::Int(4)]),
                ])
            );
        }
    }

    #[test]
    fn test_parse_parenthesized_expr() {
        // Single element without comma should be parenthesized expr, not tuple
        let result = parse("(42)");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            assert_eq!(expr, Expr::Int(42));
        }
    }

    #[test]
    fn test_parse_parenthesized_complex() {
        let result = parse("(1 + 2)");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            assert!(matches!(expr, Expr::BinOp(_, _, _)));
        }
    }

    #[test]
    fn test_parse_tuple_with_spaces() {
        let result = parse("( 1 , 2 , 3 )");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            assert_eq!(
                expr,
                Expr::Tuple(vec![Expr::Int(1), Expr::Int(2), Expr::Int(3)])
            );
        }
    }

    // Test tuple projection parsing
    #[test]
    fn test_parse_tuple_proj_simple() {
        let result = parse("t.0");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            assert_eq!(
                expr,
                Expr::TupleProj(Box::new(Expr::Var("t".to_string())), 0)
            );
        }
    }

    #[test]
    fn test_parse_tuple_proj_index_1() {
        let result = parse("pair.1");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            assert_eq!(
                expr,
                Expr::TupleProj(Box::new(Expr::Var("pair".to_string())), 1)
            );
        }
    }

    #[test]
    fn test_parse_tuple_proj_chained() {
        let result = parse("t.0.1");
        assert!(result.is_ok());
        if let Ok(expr) = result {
            assert_eq!(
                expr,
                Expr::TupleProj(
                    Box::new(Expr::TupleProj(Box::new(Expr::Var("t".to_string())), 0)),
                    1
                )
            );
        }
    }

    #[test]
    fn test_parse_tuple_proj_nested_tuple() {
        let result = parse("((1, 2), 3).0.1");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_tuple_proj_with_let() {
        let result = parse("let t = (10, 20) in t.0");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_tuple_in_let() {
        let result = parse("let pair = (42, true) in pair");
        assert!(result.is_ok());
    }

    // Test pattern matching with tuples
    #[test]
    fn test_parse_pattern_tuple_simple() {
        let result = parse("match (1, 2) with | (x, y) -> x + y");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_pattern_tuple_with_literal() {
        let result = parse("match p with | (0, 0) -> 0 | (x, y) -> x");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_pattern_tuple_nested() {
        let result = parse("match t with | ((a, b), c) -> a");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_pattern_tuple_with_wildcard() {
        let result = parse("match t with | (x, _) -> x");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_pattern_tuple_empty() {
        let result = parse("match t with | () -> 0");
        assert!(result.is_ok());
    }

    // Test complex combinations
    #[test]
    fn test_parse_tuple_function_return() {
        let result = parse("fun x -> (x, x + 1)");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_tuple_in_app() {
        let result = parse("f (1, 2)");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_tuple_proj_in_binop() {
        let result = parse("t.0 + t.1");
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_tuple_complex() {
        let result = parse("let swap = fun p -> (p.1, p.0) in swap (5, 10)");
        assert!(result.is_ok());
    }

    // String literal tests
    #[test]
    fn test_parse_string_literal() {
        let result = parse(r#""hello""#);
        assert!(result.is_ok());
        // Should desugar to: Cons 'h' (Cons 'e' (Cons 'l' (Cons 'l' (Cons 'o' Nil))))
        if let Ok(expr) = result {
            // Verify it's a Constructor "Cons"
            assert!(matches!(expr, Expr::Constructor(name, _) if name == "Cons"));
        }
    }

    #[test]
    fn test_parse_empty_string() {
        let result = parse(r#""""#);
        assert!(result.is_ok());
        // Empty string should desugar to: Nil
        if let Ok(expr) = result {
            assert_eq!(expr, Expr::Constructor("Nil".to_string(), vec![]));
        }
    }

    #[test]
    fn test_parse_string_escape_newline() {
        let result = parse(r#""hello\nworld""#);
        assert!(result.is_ok());
        // Should parse with a newline character in the middle
    }

    #[test]
    fn test_parse_string_escape_tab() {
        let result = parse(r#""tab\there""#);
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_string_escape_quote() {
        let result = parse(r#""quote\"inside""#);
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_string_escape_backslash() {
        let result = parse(r#""backslash\\""#);
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_string_escape_single_quote() {
        let result = parse(r#""single\'quote""#);
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_string_in_let() {
        let result = parse(r#"let s = "hello" in s"#);
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_string_comparison() {
        let result = parse(r#""hello" == "hello""#);
        assert!(result.is_ok());
    }

    #[test]
    fn test_parse_string_in_function() {
        let result = parse(r#"let greet = fun name -> "Hello" in greet "World""#);
        assert!(result.is_ok());
    }

    #[test]
    fn test_string_desugaring_abc() {
        // Verify that "abc" parses into the correct List Char structure
        let result = parse(r#""abc""#);
        assert!(result.is_ok());
        if let Ok(expr) = result {
            // Should be: Cons 'a' (Cons 'b' (Cons 'c' Nil))
            match expr {
                Expr::Constructor(name, args) if name == "Cons" => {
                    assert_eq!(args.len(), 2);
                    // First arg should be 'a'
                    assert_eq!(args[0], Expr::Char('a'));
                    // Second arg should be Cons 'b' ...
                    match &args[1] {
                        Expr::Constructor(name2, args2) if name2 == "Cons" => {
                            assert_eq!(args2.len(), 2);
                            assert_eq!(args2[0], Expr::Char('b'));
                            // Third should be Cons 'c' Nil
                            match &args2[1] {
                                Expr::Constructor(name3, args3) if name3 == "Cons" => {
                                    assert_eq!(args3.len(), 2);
                                    assert_eq!(args3[0], Expr::Char('c'));
                                    // Fourth should be Nil
                                    assert_eq!(
                                        args3[1],
                                        Expr::Constructor("Nil".to_string(), vec![])
                                    );
                                }
                                _ => panic!("Expected third Cons"),
                            }
                        }
                        _ => panic!("Expected second Cons"),
                    }
                }
                _ => panic!("Expected Constructor"),
            }
        }
    }

    #[test]
    fn test_data_payload_fields_are_atomic() {
        let expr = parse("data P = P Int Int in 0").unwrap();
        let Expr::TypeDef { constructors, .. } = &expr else {
            panic!("expected TypeDef, got {expr:?}");
        };
        let expected = vec![(
            "P".to_string(),
            vec![
                TypeAnnotation::Concrete("Int".to_string()),
                TypeAnnotation::Concrete("Int".to_string()),
            ],
        )];
        assert_eq!(constructors, &expected);

        let expr = parse("data Str = SNil | SCons Char Str in 0").unwrap();
        let Expr::TypeDef { constructors, .. } = &expr else {
            panic!("expected TypeDef, got {expr:?}");
        };
        assert_eq!(constructors[1].0, "SCons");
        assert_eq!(constructors[1].1.len(), 2);
    }

    #[test]
    fn test_data_payload_application_needs_parens() {
        let expr = parse("data List a = Nil | Cons a (List a) in 0").unwrap();
        let Expr::TypeDef { constructors, .. } = &expr else {
            panic!("expected TypeDef, got {expr:?}");
        };
        let expected_fields = vec![
            TypeAnnotation::Var("a".to_string()),
            TypeAnnotation::App(
                "List".to_string(),
                vec![TypeAnnotation::Var("a".to_string())],
            ),
        ];
        assert_eq!(constructors[1].1, expected_fields);
    }

    #[test]
    fn test_data_payload_display_round_trips() {
        let parsed = parse("data List a = Nil | Cons a (List a) in 0").unwrap();
        let printed = format!("{parsed}");
        assert_eq!(printed, "(data List a = Nil | Cons a (List a) in 0)");
        assert_eq!(parse(&printed).unwrap(), parsed);

        let program = parse_program("data Tree a = Leaf | Node (Tree a) a (Tree a) ;\n0").unwrap();
        assert_eq!(
            format!("{program}"),
            "(data Tree a = Leaf | Node (Tree a) a (Tree a); 0)"
        );
    }

    #[test]
    fn test_type_application_is_left_associative() {
        let expr = parse("fun (w : Wrap Option Int) -> w").unwrap();
        let Expr::Fun(_, Some(ann), _) = &expr else {
            panic!("expected annotated Fun, got {expr:?}");
        };
        let expected = TypeAnnotation::App(
            "Wrap".to_string(),
            vec![
                TypeAnnotation::Concrete("Option".to_string()),
                TypeAnnotation::Concrete("Int".to_string()),
            ],
        );
        assert_eq!(*ann, expected);
    }

    #[test]
    fn test_variable_headed_type_application() {
        let expr = parse("fun (x : f a) -> x").unwrap();
        let Expr::Fun(_, Some(ann), _) = &expr else {
            panic!("expected annotated Fun, got {expr:?}");
        };
        let expected =
            TypeAnnotation::VarApp("f".to_string(), vec![TypeAnnotation::Var("a".to_string())]);
        assert_eq!(*ann, expected);
        assert_eq!(format!("{expr}"), "(fun (x : f a) -> x)");
        let decl = parse("data Fix f = In (f (Fix f)) in 0").unwrap();
        assert_eq!(format!("{decl}"), "(data Fix f = In (f (Fix f)) in 0)");
        assert_eq!(parse(&format!("{decl}")).unwrap(), decl);
    }

    #[test]
    fn test_applied_let_annotations_parse() {
        for source in [
            "let x : f a = y in x",
            "let x : List a = y in x",
            "let x : Either a b = y in x",
        ] {
            let expr = parse(source).unwrap();
            let Expr::Let(_, Some(_), _, _) = &expr else {
                panic!("expected annotated Let for {source}, got {expr:?}");
            };
        }
    }

    fn op_var(name: &str) -> Expr {
        Expr::Var(name.to_string())
    }

    fn op_int(n: i64) -> Expr {
        Expr::Int(n)
    }

    fn op_bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
        Expr::BinOp(op, Box::new(lhs), Box::new(rhs))
    }

    fn op_user(sym: &str, lhs: Expr, rhs: Expr) -> Expr {
        Expr::App(
            Box::new(Expr::App(Box::new(op_var(sym)), Box::new(lhs))),
            Box::new(rhs),
        )
    }

    fn op_eta(op: BinOp) -> Expr {
        Expr::Fun(
            "$lhs".to_string(),
            None,
            Box::new(Expr::Fun(
                "$rhs".to_string(),
                None,
                Box::new(op_bin(op, op_var("$lhs"), op_var("$rhs"))),
            )),
        )
    }

    #[test]
    fn builtin_levels_are_unchanged() {
        let expected = op_bin(
            BinOp::Eq,
            op_bin(
                BinOp::Add,
                op_int(1),
                op_bin(BinOp::Mul, op_int(2), op_int(3)),
            ),
            op_int(7),
        );
        assert_eq!(parse("1 + 2 * 3 == 7"), Ok(expected));
    }

    #[test]
    fn minus_before_a_digit_stays_with_the_literal() {
        assert_eq!(
            parse("a ==-1"),
            Ok(op_bin(BinOp::Eq, op_var("a"), op_int(-1)))
        );
        assert_eq!(
            parse("a *-2"),
            Ok(op_bin(BinOp::Mul, op_var("a"), op_int(-2)))
        );
    }

    #[test]
    fn minus_glued_to_a_digit_is_a_negative_literal_argument() {
        let expected = Expr::App(Box::new(op_var("x")), Box::new(op_int(-1)));
        assert_eq!(parse("x-1"), Ok(expected));
    }

    #[test]
    fn dash_dash_after_an_operator_is_a_comment() {
        assert_eq!(
            parse("1 +-- note\n2"),
            Ok(op_bin(BinOp::Add, op_int(1), op_int(2)))
        );
    }

    #[test]
    fn prefix_minus_binds_like_binary_minus() {
        let negate = |inner: Expr| Expr::Neg(Box::new(inner));
        assert_eq!(
            parse("- 1 - 2"),
            Ok(op_bin(BinOp::Sub, negate(op_int(1)), op_int(2)))
        );
        assert_eq!(
            parse("- 1 * 2"),
            Ok(negate(op_bin(BinOp::Mul, op_int(1), op_int(2))))
        );
        assert_eq!(parse("-x"), Ok(negate(op_var("x"))));
        assert_eq!(
            parse("a * - b"),
            Ok(op_bin(BinOp::Mul, op_var("a"), negate(op_var("b"))))
        );
    }

    #[test]
    fn prefix_minus_negates_a_whole_application() {
        let app = Expr::App(Box::new(op_var("f")), Box::new(op_var("x")));
        assert_eq!(parse("- f x"), Ok(Expr::Neg(Box::new(app))));
    }

    #[test]
    fn minus_between_application_operands_stays_binary() {
        assert_eq!(
            parse("f -x"),
            Ok(op_bin(BinOp::Sub, op_var("f"), op_var("x")))
        );
        assert!(parse("1 -").is_err());
    }

    #[test]
    fn comparisons_still_do_not_chain() {
        assert!(parse("1 < 2 < 3").is_err());
    }

    #[test]
    fn user_operator_applies_curried() {
        assert_eq!(
            parse("a <+> b"),
            Ok(op_user("<+>", op_var("a"), op_var("b")))
        );
    }

    #[test]
    fn user_operator_is_infixl_9() {
        assert_eq!(
            parse("a + b <+> c"),
            Ok(op_bin(
                BinOp::Add,
                op_var("a"),
                op_user("<+>", op_var("b"), op_var("c"))
            ))
        );
        assert_eq!(
            parse("a <+> b <+> c"),
            Ok(op_user(
                "<+>",
                op_user("<+>", op_var("a"), op_var("b")),
                op_var("c")
            ))
        );
        let f_x = Expr::App(Box::new(op_var("f")), Box::new(op_var("x")));
        let g_y = Expr::App(Box::new(op_var("g")), Box::new(op_var("y")));
        assert_eq!(parse("f x <+> g y"), Ok(op_user("<+>", f_x, g_y)));
    }

    #[test]
    fn backtick_identifier_is_an_infix_application() {
        let expected = op_bin(
            BinOp::Mul,
            op_user("div", op_var("a"), op_var("b")),
            op_var("c"),
        );
        assert_eq!(parse("a `div` b * c"), Ok(expected));
    }

    #[test]
    fn parenthesised_user_operator_is_a_variable() {
        assert_eq!(parse("(<+>)"), Ok(op_var("<+>")));
        assert_eq!(parse("( <+> )"), Ok(op_var("<+>")));
    }

    #[test]
    fn parenthesised_builtin_operator_is_eta_expanded() {
        assert_eq!(parse("(+)"), Ok(op_eta(BinOp::Add)));
        assert_eq!(parse("(==)"), Ok(op_eta(BinOp::Eq)));
    }

    #[test]
    fn parentheses_around_literals_and_tuples_are_unchanged() {
        assert_eq!(parse("(-1)"), Ok(op_int(-1)));
        assert_eq!(parse("()"), Ok(Expr::Tuple(vec![])));
        assert_eq!(parse("(1, 2)"), Ok(Expr::Tuple(vec![op_int(1), op_int(2)])));
    }

    #[test]
    fn let_binds_a_user_operator() {
        let parsed = parse("let (<+>) = fun x -> fun y -> x in 1 <+> 2");
        let Ok(Expr::Let(name, _, _, body)) = parsed else {
            panic!("expected a let expression, got {parsed:?}");
        };
        assert_eq!(name, "<+>");
        assert_eq!(*body, op_user("<+>", op_int(1), op_int(2)));
    }

    #[test]
    fn builtin_and_reserved_operators_cannot_be_bound() {
        assert!(parse("let (+) = 1 in 2").is_err());
        assert!(parse("let (->) = 1 in 2").is_err());
    }

    #[test]
    fn reserved_spellings_are_not_operators() {
        assert!(parse("a | b").is_err());
        assert!(parse("a -> b").is_err());
        assert!(parse("(|)").is_err());
        assert!(parse("a :: b").is_err());
    }

    #[test]
    fn top_level_declarations_bind_operators() {
        let source = "class Sem a where { (<+>) : a -> a -> a };\n\
                      instance Sem Int where { (<+>) = fun x -> fun y -> x + y };\n\
                      let (|>) = fun x -> fun f -> f x;\n\
                      1 <+> 2 |> (fun n -> n)";
        let program = parse_program(source).expect("program should parse");
        assert!(matches!(
            &program.decls[0],
            Decl::Class { methods, .. } if methods[0].0 == "<+>"
        ));
        assert!(matches!(
            &program.decls[1],
            Decl::Instance { methods, .. } if methods[0].0 == "<+>"
        ));
        assert!(matches!(&program.decls[2], Decl::Let { name, .. } if name == "|>"));
        let Some(Expr::App(outer, _)) = &program.body else {
            panic!("expected an application body, got {:?}", program.body);
        };
        let Expr::App(head, _) = outer.as_ref() else {
            panic!("expected a curried application, got {outer:?}");
        };
        assert_eq!(**head, op_var("|>"));
    }

    fn sec(body: Expr) -> Expr {
        Expr::Fun("$sec".to_string(), None, Box::new(body))
    }

    #[test]
    fn right_builtin_section() {
        let want = sec(op_bin(BinOp::Add, op_var("$sec"), op_int(1)));
        assert_eq!(parse("(+ 1)").unwrap(), want);
    }

    #[test]
    fn left_builtin_section() {
        let want = sec(op_bin(BinOp::Add, op_int(1), op_var("$sec")));
        assert_eq!(parse("(1 +)").unwrap(), want);
    }

    #[test]
    fn user_operator_sections() {
        let right = sec(op_user("<+>", op_var("$sec"), op_var("b")));
        assert_eq!(parse("(<+> b)").unwrap(), right);
        let left = sec(op_user("<+>", op_var("a"), op_var("$sec")));
        assert_eq!(parse("(a <+>)").unwrap(), left);
    }

    #[test]
    fn backtick_sections() {
        let right = sec(op_user("div", op_var("$sec"), op_int(2)));
        assert_eq!(parse("(`div` 2)").unwrap(), right);
        let left = sec(op_user("div", op_int(10), op_var("$sec")));
        assert_eq!(parse("(10 `div`)").unwrap(), left);
    }

    #[test]
    fn section_operands_follow_fixity() {
        let product = op_bin(BinOp::Mul, op_var("a"), op_var("b"));
        let left = sec(op_bin(BinOp::Add, product.clone(), op_var("$sec")));
        assert_eq!(parse("(a * b +)").unwrap(), left);
        let right = sec(op_bin(BinOp::Add, op_var("$sec"), product));
        assert_eq!(parse("(+ a * b)").unwrap(), right);
        assert!(parse("(a + b *)").is_err());
        assert!(parse("(* a + b)").is_err());
        assert!(parse("(+ b + c)").is_err());
    }

    #[test]
    fn minus_is_not_a_section() {
        let negate = |inner: Expr| Expr::Neg(Box::new(inner));
        assert_eq!(parse("(- 1)"), Ok(negate(op_int(1))));
        assert_eq!(parse("(- x)"), Ok(negate(op_var("x"))));
        assert_eq!(
            parse("(- x + 1)"),
            Ok(op_bin(BinOp::Add, negate(op_var("x")), op_int(1)))
        );
        assert_eq!(parse("(-1)").unwrap(), op_int(-1));
        assert!(parse("(- )").is_err());
        assert!(matches!(parse("(x -)"), Ok(Expr::Fun(..))));
        let plus_negated = op_bin(BinOp::Add, op_var(SECTION_PARAM), negate(op_var("x")));
        assert_eq!(
            parse("(+ - x)"),
            Ok(Expr::Fun(
                SECTION_PARAM.to_string(),
                None,
                Box::new(plus_negated)
            ))
        );
    }

    #[test]
    fn malformed_sections_are_errors() {
        assert!(parse("(a +, b)").is_err());
        assert!(parse("(a + + b)").is_err());
    }

    #[test]
    fn parens_and_tuples_still_parse() {
        let sum = op_bin(BinOp::Add, op_var("a"), op_var("b"));
        assert_eq!(parse("(a + b)").unwrap(), sum);
        let tuple = Expr::Tuple(vec![op_int(1), op_bin(BinOp::Add, op_int(2), op_int(3))]);
        assert_eq!(parse("(1, 2 + 3)").unwrap(), tuple);
        let inner = sec(op_bin(BinOp::Add, op_var("$sec"), op_int(1)));
        assert_eq!(parse("((+ 1))").unwrap(), inner);
    }

    #[test]
    fn section_in_application() {
        let section = sec(op_bin(BinOp::Add, op_var("$sec"), op_int(1)));
        let want = Expr::App(
            Box::new(Expr::App(Box::new(op_var("f")), Box::new(section))),
            Box::new(op_var("x")),
        );
        assert_eq!(parse("f (+ 1) x").unwrap(), want);
    }

    #[test]
    fn parses_fixity_declarations() {
        let decls = parse_program("infixr 5 ++; infixl 7 `div`, <+>; infix 4 <=>; 1")
            .unwrap()
            .decls;
        let expected = vec![
            Decl::Fixity {
                assoc: Assoc::Right,
                prec: 5,
                ops: vec!["++".to_string()],
            },
            Decl::Fixity {
                assoc: Assoc::Left,
                prec: 7,
                ops: vec!["div".to_string(), "<+>".to_string()],
            },
            Decl::Fixity {
                assoc: Assoc::NonAssoc,
                prec: 4,
                ops: vec!["<=>".to_string()],
            },
        ];
        assert_eq!(decls, expected);
    }

    #[test]
    fn malformed_fixity_declarations_are_errors() {
        assert!(parse_program("infixl 6 +; 1").is_err());
        assert!(parse_program("infixr 5 ->; 1").is_err());
        assert!(parse_program("infixl 10 <+>; 1").is_err());
        assert!(parse_program("infixl 6 <+>, <+>; 1").is_err());
        assert!(parse_program("infixl <+>; 1").is_err());
        assert!(parse_program("infixl 6 <+> 1").is_err());
    }

    #[test]
    fn fixity_words_are_keywords() {
        assert!(parse("let infix = 1 in infix").is_err());
        assert!(parse("let infixl = 1 in infixl").is_err());
        assert!(parse("let infixr = 1 in infixr").is_err());
        assert!(parse("let infixer = 1 in infixer").is_ok());
    }

    fn right_nested_plus_plus() -> Expr {
        op_user("++", op_var("a"), op_user("++", op_var("b"), op_var("c")))
    }

    #[test]
    fn infixr_declaration_makes_chains_right_nested() {
        let program = parse_program("infixr 5 ++;\na ++ b ++ c").unwrap();
        assert_eq!(program.body, Some(right_nested_plus_plus()));
    }

    #[test]
    fn fixity_declaration_after_use_applies() {
        let program =
            parse_program("let f = fun a -> fun b -> fun c -> a ++ b ++ c;\ninfixr 5 ++;\nf")
                .unwrap();
        let expected = ["c", "b", "a"]
            .iter()
            .fold(right_nested_plus_plus(), |body, param| {
                Expr::Fun((*param).to_string(), None, Box::new(body))
            });
        assert!(matches!(&program.decls[0], Decl::Let { value, .. } if *value == expected));
    }

    #[test]
    fn declared_non_associative_operator_cannot_chain() {
        assert!(parse_program("infix 4 <=>;\na <=> b").is_ok());
        assert!(parse_program("infix 4 <=>;\na <=> b <=> c").is_err());
    }

    #[test]
    fn declared_precedence_mixes_with_builtins() {
        let program = parse_program("infixl 6 <+>;\na <+> b + c").unwrap();
        let left = op_bin(
            BinOp::Add,
            op_user("<+>", op_var("a"), op_var("b")),
            op_var("c"),
        );
        assert_eq!(program.body, Some(left));
        let program = parse_program("infixl 6 <+>;\na + b <+> c").unwrap();
        let right = op_user(
            "<+>",
            op_bin(BinOp::Add, op_var("a"), op_var("b")),
            op_var("c"),
        );
        assert_eq!(program.body, Some(right));
        assert!(parse_program("infixr 6 <+>;\na + b <+> c").is_err());
    }

    #[test]
    fn duplicate_fixity_declarations_are_errors() {
        assert!(parse_program("infixl 6 <+>;\ninfixr 6 <+>;\n1").is_err());
        assert!(parse_program("infixl 6 <+>;\ninfixl 6 <+>;\n1").is_err());
    }

    #[test]
    fn backtick_fixity_declaration_applies() {
        let program = parse_program("infixl 5 `div`;\na `div` b * c").unwrap();
        let expected = op_user(
            "div",
            op_var("a"),
            op_bin(BinOp::Mul, op_var("b"), op_var("c")),
        );
        assert_eq!(program.body, Some(expected));
    }

    #[test]
    fn sections_respect_declared_fixity() {
        let program = parse_program("infixl 5 <+>;\n(<+> a + b)").unwrap();
        let sum = op_bin(BinOp::Add, op_var("a"), op_var("b"));
        assert_eq!(program.body, Some(sec(op_user("<+>", op_var("$sec"), sum))));
        assert!(parse_program("(<+> a + b)").is_err());
    }

    #[test]
    fn fixity_declarations_are_top_level_only() {
        assert!(parse_program("let y = 1 in infixl 6 <+>; y").is_err());
    }

    #[test]
    fn fixity_text_inside_strings_is_ignored() {
        let program = parse_program("let s = \"infixr 5 ++;\";\na ++ b ++ c").unwrap();
        let left = op_user("++", op_user("++", op_var("a"), op_var("b")), op_var("c"));
        assert_eq!(program.body, Some(left));
    }

    #[test]
    fn parse_program_with_fixities_extends_and_returns_the_base() {
        let right = Fixity {
            assoc: Assoc::Right,
            prec: 5,
        };
        let mut base = FixityTable::default();
        base.insert("++", right);
        let (program, table) = parse_program_with_fixities("a ++ b ++ c", &base).unwrap();
        assert_eq!(program.body, Some(right_nested_plus_plus()));
        assert_eq!(table, base);
        let (_, extended) = parse_program_with_fixities("infixl 7 <+>;\n1", &base).unwrap();
        let declared = Fixity {
            assoc: Assoc::Left,
            prec: 7,
        };
        assert_eq!(extended.lookup(&InfixOp::User("<+>".to_string())), declared);
        assert_eq!(extended.lookup(&InfixOp::User("++".to_string())), right);
    }

    fn entity(name: &str, members: Members) -> ImportItem {
        ImportItem::Entity {
            name: name.to_string(),
            members,
        }
    }

    fn value(name: &str) -> ImportItem {
        ImportItem::Value(name.to_string())
    }

    fn only_import(src: &str) -> ImportDecl {
        let program = parse_program(src).unwrap();
        match &program.decls[0] {
            Decl::Import(import) => import.clone(),
            other => panic!("expected an import, got {other:?}"),
        }
    }

    #[test]
    fn module_header_parses_every_export_form() {
        let src = "module (double, (>>=), Tree(..), Shape, Eq(eq, (<+>)), module L);\n1";
        let program = parse_program(src).unwrap();
        let eq_members = Members::Listed(vec!["eq".to_string(), "<+>".to_string()]);
        let exports = vec![
            ExportItem::Item(value("double")),
            ExportItem::Item(value(">>=")),
            ExportItem::Item(entity("Tree", Members::All)),
            ExportItem::Item(entity("Shape", Members::NameOnly)),
            ExportItem::Item(entity("Eq", eq_members)),
            ExportItem::Module("L".to_string()),
        ];
        assert_eq!(program.decls, vec![Decl::Module { exports }]);
        assert_eq!(program.body, Some(Expr::Int(1)));
    }

    #[test]
    fn import_forms_parse() {
        let plain = ImportDecl {
            path: "lib.par".to_string(),
            qualified: false,
            alias: None,
            items: ImportList::All,
        };
        assert_eq!(only_import("import \"lib.par\";\n1"), plain);
        let selective = vec![value("f"), entity("T", Members::All), value("<+>")];
        let parsed = only_import("import \"p\" (f, T(..), (<+>));\n1");
        assert_eq!(parsed.items, ImportList::Only(selective));
        let parsed = only_import("import \"p\" hiding (map);\n1");
        assert_eq!(parsed.items, ImportList::Hiding(vec![value("map")]));
        let parsed = only_import("import \"p\" as M;\n1");
        assert_eq!(parsed.alias, Some("M".to_string()));
        let listed = Members::Listed(vec!["A".to_string(), "B".to_string()]);
        let qualified = ImportDecl {
            path: "std/list.par".to_string(),
            qualified: true,
            alias: Some("L".to_string()),
            items: ImportList::Only(vec![entity("C", listed)]),
        };
        let parsed = only_import("import qualified \"std/list.par\" as L (C(A, B));\n1");
        assert_eq!(parsed, qualified);
        let parsed = only_import("import \"p\" ();\n1");
        assert_eq!(parsed.items, ImportList::Only(Vec::new()));
        let parsed = only_import("import \"p\" (T());\n1");
        let bare = vec![entity("T", Members::NameOnly)];
        assert_eq!(parsed.items, ImportList::Only(bare));
        let program = parse_program("import \"a.par\";\nimport \"b.par\" as B;\n1").unwrap();
        assert_eq!(program.decls.len(), 2);
    }

    #[test]
    fn qualified_import_needs_an_alias() {
        assert!(parse_program("import qualified \"p\";\n1").is_err());
    }

    #[test]
    fn imports_must_precede_declarations() {
        assert!(parse_program("let x = 1;\nimport \"a.par\";\nx").is_err());
    }

    #[test]
    fn module_header_must_come_first() {
        assert!(parse_program("import \"a.par\";\nmodule (x);\n1").is_err());
    }

    #[test]
    fn contextual_import_words_stay_identifiers() {
        let src = "let as = 1;\nlet hiding = 2;\nlet qualified = 3;\nas + hiding + qualified";
        let program = parse_program(src).unwrap();
        assert!(matches!(program.body, Some(Expr::BinOp(..))));
        let program = parse_program("import \"a.par\" as M;\nlet as = 1;\nas").unwrap();
        assert_eq!(program.decls.len(), 2);
    }

    #[test]
    fn import_and_module_are_keywords() {
        assert!(parse_program("let import = 1;\nimport").is_err());
        assert!(parse_program("let module = 1;\n1").is_err());
    }

    #[test]
    fn words_with_keyword_prefixes_still_parse() {
        let src = "let modulo = 1;\nlet importance = 2;\nmodulo + importance";
        let program = parse_program(src).unwrap();
        assert_eq!(program.decls.len(), 2);
    }

    #[test]
    fn data_deriving_clause_parses_in_both_forms() {
        let src = "data T a = A | B a (T a) deriving (Eq, Ord, Show);\n0";
        let program = parse_program(src).unwrap();
        let Decl::Data {
            constructors,
            deriving,
            ..
        } = &program.decls[0]
        else {
            panic!("expected a data declaration");
        };
        assert_eq!(constructors.len(), 2);
        assert_eq!(constructors[1].1.len(), 2);
        assert_eq!(deriving.join(","), "Eq,Ord,Show");
        let expected = "(data T a = A | B a (T a) deriving (Eq, Ord, Show); 0)";
        assert_eq!(program.to_string(), expected);
        let single = parse_program("data C = R | G deriving Eq;\n0").unwrap();
        let Decl::Data { deriving, .. } = &single.decls[0] else {
            panic!("expected a data declaration");
        };
        assert_eq!(deriving.join(","), "Eq");
        let plain = parse_program("data C = R | G;\n0").unwrap();
        let Decl::Data { deriving, .. } = &plain.decls[0] else {
            panic!("expected a data declaration");
        };
        assert!(deriving.is_empty());
        assert_eq!(plain.to_string(), "(data C = R | G; 0)");
    }

    #[test]
    fn deriving_is_a_contextual_word() {
        assert!(parse_program("data T a = A deriving;\n0").is_err());
        assert!(parse_program("data T = A deriving ();\n0").is_err());
        assert!(parse("data T = A deriving Eq in 0").is_err());
        let program = parse_program("let deriving = 1;\nderiving + 1").unwrap();
        assert_eq!(program.decls.len(), 1);
    }

    #[test]
    fn parse_outline_reads_imports_before_fixities_are_known() {
        let src = "module (x);\nimport \"a.par\";\nimport qualified \"b.par\" as B (f);\nlet x = 1 ++ 2 ++ 3;\nx";
        let outline = parse_outline(src).unwrap();
        assert_eq!(outline.decls.len(), 4);
        let imports: Vec<ImportDecl> = outline
            .decls
            .into_iter()
            .filter_map(|decl| match decl {
                Decl::Import(import) => Some(import),
                _ => None,
            })
            .collect();
        assert_eq!(
            imports,
            vec![
                ImportDecl {
                    path: "a.par".to_string(),
                    qualified: false,
                    alias: None,
                    items: ImportList::All,
                },
                ImportDecl {
                    path: "b.par".to_string(),
                    qualified: true,
                    alias: Some("B".to_string()),
                    items: ImportList::Only(vec![ImportItem::Value("f".to_string())]),
                },
            ]
        );
    }

    #[test]
    fn import_round_trips_through_display() {
        let src = "import qualified \"std/list.par\" as L hiding (map, (++));\n1";
        let expected = "(import qualified \"std/list.par\" as L hiding (map, (++)); 1)";
        assert_eq!(parse_program(src).unwrap().to_string(), expected);
        let sources = [
            "module (double, (>>=), Tree(..), Shape, Eq(eq, (<+>)), module L);\n1",
            "module ();\n1",
            "import \"lib.par\";\n1",
            "import \"p\" (f, T(..), C(A, (<+>)), (<+>));\n1",
            "import \"p\" hiding (map);\n1",
            "import \"p\" as M ();\n1",
            src,
        ];
        for source in sources {
            let program = parse_program(source).unwrap();
            let text = match &program.decls[0] {
                Decl::Module { exports } => crate::ast::module_decl_text(exports),
                Decl::Import(import) => crate::ast::import_decl_text(import),
                other => panic!("expected a module header or an import, got {other:?}"),
            };
            let reparsed = parse_program(&format!("{text};\n1")).unwrap();
            assert_eq!(reparsed, program, "{source}");
        }
    }

    #[test]
    fn qualified_names_parse_to_dotted_strings() {
        let var = |name: &str| Expr::Var(name.to_string());
        let ctor = |name: &str, args: Vec<Expr>| Expr::Constructor(name.to_string(), args);
        let applied = |name: &str| {
            let left = Expr::App(Box::new(var(name)), Box::new(Expr::Int(1)));
            Expr::App(Box::new(left), Box::new(Expr::Int(2)))
        };
        assert_eq!(parse("M.f"), Ok(var("M.f")));
        assert_eq!(parse("(M.++)"), Ok(var("M.++")));
        assert_eq!(parse("M.Nil"), Ok(ctor("M.Nil", vec![])));
        let cons = ctor("M.Cons", vec![Expr::Int(1), ctor("M.Nil", vec![])]);
        assert_eq!(parse("M.Cons 1 M.Nil"), Ok(cons));
        assert_eq!(parse("1 M.++ 2"), Ok(applied("M.++")));
        assert_eq!(parse("1 `M.f` 2"), Ok(applied("M.f")));
        let field = Expr::FieldAccess(Box::new(var("M.r")), "x".to_string());
        assert_eq!(parse("M.r.x"), Ok(field));
        let spaced = Expr::FieldAccess(Box::new(ctor("M", vec![])), "f".to_string());
        assert_eq!(parse("M .f"), Ok(spaced));
        assert_eq!(parse("x.0"), Ok(Expr::TupleProj(Box::new(var("x")), 0)));
    }

    /// The variable `name`, for the composition tests.
    fn compose_var(name: &str) -> Expr {
        Expr::Var(name.to_string())
    }

    /// `left . right` as the parser builds it from `compose_function`.
    fn composed(left: Expr, right: Expr) -> Expr {
        let partial = Expr::App(Box::new(crate::fixity::compose_function()), Box::new(left));
        Expr::App(Box::new(partial), Box::new(right))
    }

    #[test]
    fn composition_needs_whitespace_after_the_dot() {
        let fg = || composed(compose_var("f"), compose_var("g"));
        assert_eq!(parse("f . g"), Ok(fg()));
        assert_eq!(parse("f. g"), Ok(fg()));
        assert_eq!(parse("f .  g"), Ok(fg()));
        assert_eq!(parse("f .\n g"), Ok(fg()));
        assert_eq!(parse("f . -- c\n g"), Ok(fg()));
        let field = Expr::FieldAccess(Box::new(compose_var("f")), "g".to_string());
        assert_eq!(parse("f.g"), Ok(field.clone()));
        assert_eq!(parse("f .g"), Ok(field));
        assert!(parse("f .-- c\n g").is_err());
        assert!(parse("f .{- c -} g").is_err());
    }

    #[test]
    fn composition_with_trailing_dot_and_nothing_else_is_an_error() {
        assert!(parse("f .").is_err());
    }

    #[test]
    fn composition_with_trailing_dot_and_space_is_an_error() {
        assert!(parse("f . ").is_err());
    }

    #[test]
    fn composition_with_trailing_dot_and_newline_is_an_error() {
        assert!(parse("f .\n").is_err());
    }

    #[test]
    fn composition_is_infixr_9() {
        let tail = composed(compose_var("g"), compose_var("h"));
        assert_eq!(parse("f . g . h"), Ok(composed(compose_var("f"), tail)));
        let fg = composed(compose_var("f"), compose_var("g"));
        let sum = Expr::BinOp(BinOp::Add, Box::new(compose_var("a")), Box::new(fg));
        assert_eq!(parse("a + f . g"), Ok(sum));
        let fx = Expr::App(Box::new(compose_var("f")), Box::new(compose_var("x")));
        assert_eq!(parse("f x . g"), Ok(composed(fx, compose_var("g"))));
        let want = Fixity {
            assoc: Assoc::Right,
            prec: 9,
        };
        assert_eq!(FixityTable::default().lookup(&InfixOp::Compose), want);
    }

    #[test]
    fn composition_conflicts_with_same_precedence_user_operators() {
        let err = parse("f . g <+> h").expect_err("conflict");
        assert!(err.contains("cannot mix operators '.' and '<+>'"), "{err}");
        let reversed = parse("f <+> g . h").expect_err("conflict");
        assert!(reversed.contains("cannot mix operators"), "{reversed}");
        assert!(parse("(f . g) <+> h").is_ok());
    }

    #[test]
    fn composition_sections() {
        let hole = || compose_var("$sec");
        let lift = |body: Expr| Expr::Fun("$sec".to_string(), None, Box::new(body));
        let right = lift(composed(hole(), compose_var("g")));
        assert_eq!(parse("(. g)"), Ok(right));
        let left_section = lift(composed(compose_var("f"), hole()));
        assert_eq!(parse("(f . )"), Ok(left_section));
        assert_eq!(
            parse("(f . g)"),
            Ok(composed(compose_var("f"), compose_var("g")))
        );
        assert!(parse("(f.)").is_err());
        assert!(parse("(.)").is_err());
    }

    #[test]
    fn qualified_builtin_operators_are_rejected() {
        assert!(parse("1 M.+ 2").is_err());
        assert!(parse("(M.+)").is_err());
        assert!(parse("(M.==)").is_err());
    }

    #[test]
    fn qualified_types_classes_and_patterns_parse() {
        let src = "instance (M.Eq a) => M.Show (M.T a) where \
                   { show = fun t -> match t with | M.Cons x M.Nil -> x | _ -> 0 };\n\
                   let f : M.T Int -> M.U = fun x -> x;\n1";
        let program = parse_program(src).unwrap();
        let text = format!("{program:?}");
        for needle in [
            "class: \"M.Show\"",
            "(\"M.Eq\", \"a\")",
            "App(\"M.T\"",
            "Concrete(\"M.U\")",
            "Constructor(\"M.Cons\"",
            "Constructor(\"M.Nil\", [])",
        ] {
            assert!(text.contains(needle), "{needle} missing in {text}");
        }
    }

    #[test]
    fn qualified_export_items_parse_and_round_trip() {
        let program = parse_program("module (M.f, M.T(..), M.C, (M.++));\n1").unwrap();
        let items = vec![
            value("M.f"),
            entity("M.T", Members::All),
            entity("M.C", Members::NameOnly),
            value("M.++"),
        ];
        let exports: Vec<ExportItem> = items.into_iter().map(ExportItem::Item).collect();
        assert!(crate::ast::module_decl_text(&exports).contains("(M.++)"));
        assert_eq!(program.decls[0], Decl::Module { exports });
    }

    #[test]
    fn test_unicode_in_string() {
        let result = parse(r#""hello 世界""#);
        assert!(result.is_ok());
    }

    #[test]
    fn test_unicode_emoji_in_string() {
        let result = parse(r#""emoji: 🎉""#);
        assert!(result.is_ok());
    }
}
