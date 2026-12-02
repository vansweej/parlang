# Parser Module Documentation

## Overview

The `parser.rs` module implements a parser for the ParLang language using the `combine` parser combinator library. It transforms source code text into an Abstract Syntax Tree (AST).

**Location**: `crates/parlang/src/parser.rs`  
**Key Exports**: `parse_expr()` and `parse_program()` functions  
**External Dependencies**: `combine` crate (v4.6)

## Purpose

The parser module is responsible for:

1. **Lexical Analysis**: Breaking source code into tokens
2. **Syntax Analysis**: Building an AST from tokens
3. **Error Reporting**: Providing meaningful error messages
4. **Operator Precedence**: Correctly parsing expressions with multiple operators
5. **Whitespace Handling**: Accepting flexible spacing in source code

## Architecture

### Parser Combinator Approach

ParLang uses **parser combinators** - small parsers that can be composed to build larger parsers:

```mermaid
graph TD
    subgraph "Atomic Parsers"
        INT[int parser]
        BOOL[bool_literal parser]
        ID[identifier parser]
    end
    
    subgraph "Composite Parsers"
        ATOM[atom parser]
        PRIMARY[primary parser]
        APP[app_expr parser]
    end
    
    subgraph "Expression Parsers"
        INFIX[infix_expr parser]
    end
    
    subgraph "Top Level"
        EXPR[expr parser]
        PROG[program parser]
    end
    
    INT --> ATOM
    BOOL --> ATOM
    ID --> ATOM
    
    ATOM --> PRIMARY
    PRIMARY --> APP
    APP --> INFIX
    INFIX --> EXPR
    EXPR --> PROG
```

### Parsing Pipeline

```mermaid
flowchart LR
    INPUT[Source Code<br/>String] --> PROG[program parser]
    PROG --> SPACES1[Skip leading spaces]
    SPACES1 --> EXPR[expr parser]
    EXPR --> INFIX[infix_expr]
    INFIX --> APP[app_expr]
    APP --> PRIMARY[primary]
    PRIMARY --> CHOICE{Choose parser}
    CHOICE -->|let| LET[let_expr]
    CHOICE -->|if| IF[if_expr]
    CHOICE -->|fun| FUN[fun_expr]
    CHOICE -->|other| ATOM[atom]
    ATOM --> OUTPUT[AST Expr]
    LET --> OUTPUT
    IF --> OUTPUT
    FUN --> OUTPUT
```

## Parser Functions

### Top-Level Parser

#### `program()`

The entry point for parsing a complete ParLang program.

```rust
pub fn program[Input]()(Input) -> Program
where [Input: Stream<Token = char>]
{
    spaces().with(expr()).skip(spaces())
}
```

**Behavior**:
- Skips leading whitespace
- Parses an expression
- Skips trailing whitespace
- Returns the parsed `Expr`

#### `parse_expr(input: &str)`

Public API function that wraps `parse_program()` and rejects declarations.

```rust
pub fn parse_expr(input: &str) -> Result<Expr, String>
```

**Parameters**:
- `input`: Source code string

**Returns**:
- `Ok(Expr)`: Successfully parsed AST
- `Err(String)`: Error message describing the parse failure

**Example**:
```rust
let result = parse_expr("1 + 2");
assert_eq!(result, Ok(Expr::BinOp(
    BinOp::Add,
    Box::new(Expr::Int(1)),
    Box::new(Expr::Int(2))
)));
```

### Atomic Parsers

#### `int()`

Parses integer literals, including negative numbers.

```rust
fn int<Input>() -> impl Parser<Input, Output = Expr>
```

**Syntax**: `42`, `-10`, `0`

**Implementation**:
```rust
let number = many1(digit()).map(|s: String| s.parse::<i64>().unwrap());
(optional(token('-')), number)
    .map(|(sign, n)| {
        if sign.is_some() {
            Expr::Int(-n)
        } else {
            Expr::Int(n)
        }
    })
```

**Features**:
- Handles negative numbers with optional `-` prefix
- Requires at least one digit
- Converts string to `i64`

#### `bool_literal()`

Parses boolean literals.

```rust
fn bool_literal<Input>() -> impl Parser<Input, Output = Expr>
```

**Syntax**: `true`, `false`

**Implementation**:
```rust
choice((
    attempt(string("true")).map(|_| Expr::Bool(true)),
    attempt(string("false")).map(|_| Expr::Bool(false)),
))
```

**Features**:
- Uses `attempt()` to backtrack on failure
- Tries `true` first, then `false`

#### `identifier()`

Parses variable names, rejecting keywords.

```rust
fn identifier<Input>() -> impl Parser<Input, Output = String>
```

**Syntax**: `x`, `myVar`, `foo_bar`, `x123`

**Rules**:
- Must start with a letter
- Can contain letters, numbers, and underscores
- Cannot be a keyword

**Keywords** (rejected):
- `let`, `in`, `if`, `then`, `else`, `fun`, `true`, `false`, `load`, `rec`, `match`, `with`, `type`, `data`, `class`, `instance`, `where`, `do`, `infix`, `infixl`, `infixr`

**Implementation**:
The shared `KEYWORDS` constant contains the reserved-word slice, which
`identifier()` checks after parsing a raw identifier.

```rust
raw_identifier().then(|name: String| {
    if KEYWORDS.contains(&name.as_str()) {
        combine::unexpected("keyword").map(move |_: ()| name.clone()).right()
    } else {
        combine::value(name).left()
    }
})
```

#### `variable()`

Parses variable references.

```rust
fn variable<Input>() -> impl Parser<Input, Output = Expr>
```

**Syntax**: Same as `identifier()`

**Implementation**:
```rust
identifier().map(Expr::Var)
```

#### `atom()`

Parses atomic expressions (literals, variables, parenthesized expressions).

```rust
fn atom[Input]()(Input) -> Expr
```

**Syntax**:
- `42` (integer)
- `true` (boolean)
- `x` (variable)
- `(expr)` (parenthesized expression)

**Implementation**:
```rust
choice((
    attempt(bool_literal()),
    attempt(int()),
    attempt(variable()),
    attempt(between(
        token('(').skip(spaces()),
        token(')'),
        expr().skip(spaces()),
    )),
))
```

**Priority**: Tries parsers in order, uses `attempt()` for backtracking

### Expression Parsers

#### `let_expr()`

Parses let bindings.

```rust
fn let_expr[Input]()(Input) -> Expr
```

**Syntax**: `let <name> [: <type>] = <value> in <body>`

**Example**:
```
let x = 42 in x + 1
```

**Implementation**: `let_expr` reads `let`, an identifier, an optional `: type` annotation (parsed by `type_annotation`), `=`, the value, `in` and the body, and builds:

```rust
Expr::Let(name, ty_ann, Box::new(value), Box::new(body))
```

The `=` ends the annotation, so a function type such as `let f : Int -> Int = fun x -> x + 1 in f 2` needs no parentheses. See `let_expr` in `crates/parlang/src/parser.rs`.

#### `if_expr()`

Parses conditional expressions.

```rust
fn if_expr[Input]()(Input) -> Expr
```

**Syntax**: `if <condition> then <then-branch> else <else-branch>`

**Example**:
```
if x > 0 then 1 else -1
```

**Implementation**:
```rust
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
```

#### `fun_expr()`

Parses function definitions.

```rust
fn fun_expr[Input]()(Input) -> Expr
```

**Syntax**: `fun <param> -> <body>` or `fun (<param> : <type>) -> <body>`

**Example**:
```
fun x -> x + 1
fun (x : Int) -> x + 1
```

**Implementation**: `fun_expr` reads `fun`, one parameter via `fun_param`, then `->` and the body:

```rust
string("fun").skip(spaces()),
fun_param(),
string("->").skip(spaces()),
```

`fun_param` accepts either a bare identifier, which carries no annotation, or `(name : type)` between parentheses. The closing `)` ends the type, so `fun (f : Int -> Int) -> f 1` needs no extra parentheses. A bare parameter cannot carry an annotation: `fun x : Int -> x` is a parse error. The result is `Expr::Fun(param, ty_ann, body)`, with `ty_ann` set only for the parenthesised form. See `fun_expr` and `fun_param` in `crates/parlang/src/parser.rs`.

#### `rec_expr()`

Parses recursive function definitions.

```rust
fn rec_expr[Input]()(Input) -> Expr
```

**Syntax**: `rec <name> -> <body>`

**Example**:
```
rec factorial -> fun n -> if n == 0 then 1 else n * factorial (n - 1)
```

**Implementation**:
```rust
(
    string("rec").skip(spaces()),
    identifier().skip(spaces()),
    string("->").skip(spaces()),
    expr(),
)
    .map(|(_, name, _, body)| Expr::Rec(name, Box::new(body)))
```

**Notes**:
- The function name is used for self-reference within the body
- The body is typically a function expression (`fun param -> ...`)
- Enables recursive algorithms without requiring Y-combinator

#### `primary()`

Parses primary expressions (let, if, rec, fun, or atoms).

```rust
fn primary[Input]()(Input) -> Expr
```

**Priority** (tries in order):
1. `let_expr()`
2. `load_expr()`
3. `if_expr()`
4. `rec_expr()`
5. `fun_expr()`
6. `atom()`

### Operator Parsers

Infix operators are parsed by a single layer over application:
`infix_expr` reads a flat chain `e0 op1 e1 op2 e2 ...` and
`crate::fixity::resolve_infix` turns it into a tree using the fixity
table (see the Operator Precedence Table below).

```mermaid
graph BT
    APP[app_expr<br/>Function Application]
    INFIX[infix_expr<br/>operator chain resolved by fixity]
    
    APP -->|Higher precedence| INFIX
    
    style APP fill:#ffcccc
    style INFIX fill:#ffffcc
```

#### `app_expr()`

Parses function application (highest precedence).

```rust
fn app_expr[Input]()(Input) -> Expr
```

**Syntax**: `f x y` (parsed as `(f x) y`)

**Associativity**: Left-associative

**Implementation**:
```rust
(primary().skip(spaces()), many(primary().skip(spaces())))
    .map(|(func, args): (Expr, Vec<Expr>)| {
        args.into_iter()
            .fold(func, |f, arg| Expr::App(Box::new(f), Box::new(arg)))
    })
```

**Example**:
- Input: `f x y`
- Parsed as: `App(App(Var("f"), Var("x")), Var("y"))`

#### `infix_expr()`

Parses an operator chain: every infix operator, built-in or user-defined.

```rust
fn infix_expr[Input]()(Input) -> Expr
```

**Syntax**: `e1 op1 e2 op2 e3 ...`, where each operator is a symbolic
operator or an identifier between backticks.

**Implementation**: `(app_expr(), many((infix_operator(), app_expr())))`,
then `resolve_infix(&current_fixities(), first, rest)`. A fixity
conflict is a committed parse error (in the lenient first pass of
`parse_program_with_fixities` it becomes a placeholder through
`fixity::tolerate`).

- `operator_symbol()` reads the longest run of operator characters; a `-`
  joins only when it is not followed by a digit or another `-`.
- `classify_operator()` maps the ten built-in spellings to `BinOp`,
  rejects reserved spellings (`=`, `->`, `<-`, `=>`, `|`, `:`, `\`, `@`,
  `~` and anything starting with `:`), and treats every other spelling
  as a user operator.
- A built-in operator becomes `Expr::BinOp`; a user operator `op`
  becomes `App(App(Var op, l), r)`.

**Example**:
- Input: `1 + 2 * 3 == 7`
- Parsed as: `BinOp(Eq, BinOp(Add, Int(1), BinOp(Mul, Int(2), Int(3))), Int(7))`

#### Operator values and sections

`atom()` tries `operator_value()` before `tuple_or_paren()`: `(<+>)`
is `Var("<+>")`, and a built-in such as `(+)` is eta-expanded to
`fun $lhs -> fun $rhs -> $lhs + $rhs`. `tuple_or_paren()` also parses
sections in the same pass: `(op e)` becomes `fun $sec -> $sec op e`
and `(e op)` becomes `fun $sec -> e op $sec`. The section operator
must end up at the root of the resolved chain, and `(- e)` is rejected.

#### Binding names and fixity declarations

`binder_name()` accepts an identifier or a parenthesised user operator;
`let`, class method signatures and instance methods use it.
`fixity_decl()` parses the top-level item `infixl N op, ...;` (also
`infixr` and `infix`) into `Decl::Fixity`.

`parse_program_with_fixities(input, base)` applies the declarations to
the whole file. A lenient first pass (installed with
`fixity::with_parse_state`) collects them while fixity errors become
placeholders; a strict second pass then re-parses with `base` plus the
declarations, unless that table is empty and nothing was suppressed.
`parse_program(input)` is the same with an empty `base`; the REPL
passes its accumulated table.

## Operator Precedence Table

| Precedence | Operators | Associativity | Example | Parsed As |
|------------|-----------|---------------|---------|-----------|
| Highest | Function application | Left | `f x y` | `(f x) y` |
| 9 | Undeclared user and backtick operators | Left | `a <+> b <+> c` | `(a <+> b) <+> c` |
| 7 | `*` `/` | Left | `2 * 3 / 4` | `(2 * 3) / 4` |
| 6 | `+` `-` | Left | `1 + 2 - 3` | `(1 + 2) - 3` |
| 4 | `==` `!=` `<` `<=` `>` `>=` | Non-assoc | `1 + 2 == 3` | `(1 + 2) == 3` |
| 0-9 | Declared user operators | As declared | `a ++ b ++ c` after `infixr 5 ++;` | `a ++ (b ++ c)` |

## Parsing Examples

### Example 1: Simple Arithmetic

**Input**: `1 + 2 * 3`

**Parsing Steps**:
1. `program()` calls `expr()`
2. `expr()` calls `infix_expr()`
3. `infix_expr()` reads the flat chain `1`, `+`, `2`, `*`, `3` (each operand via `app_expr()` → `primary()` → `atom()`)
4. `resolve_infix()` groups `2 * 3` first, because `*` (infixl 7) binds tighter than `+` (infixl 6)
5. Result: `BinOp(Add, Int(1), BinOp(Mul, Int(2), Int(3)))`

**AST**:
```rust
Expr::BinOp(
    BinOp::Add,
    Box::new(Expr::Int(1)),
    Box::new(Expr::BinOp(
        BinOp::Mul,
        Box::new(Expr::Int(2)),
        Box::new(Expr::Int(3))
    ))
)
```

### Example 2: Let Binding

**Input**: `let x = 42 in x + 1`

**Parsing Steps**:
1. `primary()` tries `let_expr()`
2. `let_expr()` parses:
   - Keyword: `let`
   - Name: `x`
   - Equals: `=`
   - Value: `42`
   - Keyword: `in`
   - Body: `x + 1`
3. Result: `Let("x", Int(42), BinOp(Add, Var("x"), Int(1)))`

**AST**:
```rust
Expr::Let(
    "x".to_string(),
    None,
    Box::new(Expr::Int(42)),
    Box::new(Expr::BinOp(
        BinOp::Add,
        Box::new(Expr::Var("x".to_string())),
        Box::new(Expr::Int(1))
    ))
)
```

### Example 3: Function Application

**Input**: `f x y`

**Parsing Steps**:
1. `app_expr()` parses:
   - Function: `f` (via `primary()`)
   - Arguments: `[x, y]` (via `many(primary())`)
2. Fold operation creates nested applications:
   - First: `App(Var("f"), Var("x"))`
   - Then: `App(App(Var("f"), Var("x")), Var("y"))`

**AST**:
```rust
Expr::App(
    Box::new(Expr::App(
        Box::new(Expr::Var("f".to_string())),
        Box::new(Expr::Var("x".to_string()))
    )),
    Box::new(Expr::Var("y".to_string()))
)
```

### Example 4: Complex Expression

**Input**: `let add = fun x -> fun y -> x + y in add 5 10`

```mermaid
graph TD
    LET[Let: name=add]
    LET --> VALUE[Value: Fun x]
    LET --> BODY[Body: App]
    
    VALUE --> FUN2[Fun: param=y]
    FUN2 --> BINOP[BinOp: Add]
    BINOP --> VARX[Var: x]
    BINOP --> VARY[Var: y]
    
    BODY --> APP1[App: func, arg1]
    APP1 --> VARADD[Var: add]
    APP1 --> INT5[Int: 5]
    BODY --> ARG2[Arg2: Int 10]
```

## Error Handling

### Parse Errors

The parser returns descriptive error messages:

```rust
pub fn parse_program(input: &str) -> Result<Program, String> {
    match program().easy_parse(input) {
        Ok((expr, rest)) => {
            if rest.is_empty() {
                Ok(expr)
            } else {
                Err(format!("Unexpected input after expression: '{}'", rest))
            }
        }
        Err(err) => Err(format!("Parse error: {}", err)),
    }
}
```

### Common Error Cases

| Error | Example | Message |
|-------|---------|---------|
| Incomplete let | `let x = 42` | Parse error: Expected "in" |
| Incomplete if | `if true then 1` | Parse error: Expected "else" |
| Invalid variable | `123abc` | Parse error: Expected identifier |
| Keyword as variable | `let let = 5 in let` | Parse error: Unexpected keyword |
| Unmatched parenthesis | `(1 + 2` | Parse error: Expected ')' |
| Unexpected input | `42 +` | Parse error: Expected expression |

## Whitespace Handling

The parser is flexible with whitespace:

```rust
// All equivalent:
parse_expr("1+2")
parse_expr("1 + 2")
parse_expr("  1  +  2  ")
parse_expr("1    +    2")

// All equivalent:
parse_expr("let x=42 in x")
parse_expr("let x = 42 in x")
parse_expr("let  x  =  42  in  x")
```

**Implementation**: Each parser calls `spaces()` to skip whitespace where appropriate.

## Testing

The parser module includes unit tests covering:

### Test Categories

1. **Basic Parsing**: Literals, variables, simple expressions
2. **Operator Tests**: All arithmetic and comparison operators
3. **Precedence Tests**: Operator precedence and parentheses
4. **Keyword Tests**: Keyword rejection
5. **Whitespace Tests**: Flexible whitespace handling
6. **Function Tests**: Functions, currying, application
7. **Complex Expressions**: Nested and realistic programs
8. **Error Cases**: Invalid syntax detection
9. **Edge Cases**: Negative numbers, comparison chaining, etc.

### Example Test

```rust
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
    assert_eq!(parse_expr("1 + 2 * 3"), Ok(expected));
}
```

## Performance Characteristics

| Operation | Complexity | Notes |
|-----------|-----------|-------|
| Parsing | O(n) | Linear in source code length |
| Backtracking | O(1) amortized | `attempt()` may retry parsers |
| Memory | O(n) | AST size proportional to input |

## Design Decisions

### Why Parser Combinators?

**Advantages**:
- ✅ **Composable**: Small parsers combine to form larger ones
- ✅ **Type-safe**: Rust's type system catches errors at compile time
- ✅ **Declarative**: Parser structure mirrors grammar
- ✅ **Maintainable**: Easy to add new syntax
- ✅ **Testable**: Each parser can be tested independently

**Trade-offs**:
- ⚠️ **Performance**: Slower than hand-written parsers
- ⚠️ **Error messages**: Can be less precise than custom messages
- ⚠️ **Learning curve**: Requires understanding combinators

### Why `combine` Library?

- Well-maintained and actively developed
- Good error messages with `EasyParser`
- Supports both streaming and non-streaming parsing
- Zero-cost abstractions where possible
- Compatible with Rust's ownership model

## Extension Points

The parser can be extended to support:

1. **More operators**: user operators need no parser change (`let (op) = ...` plus an optional fixity declaration); a new built-in operator needs a `BinOp` variant, a spelling in `classify_operator()` and a fixity in `builtin_fixity()`
2. **New keywords**: Add to `identifier()` rejection list
3. **New expression types**: Add new parser and integrate into `primary()`
4. **Comments**: Add comment parser, skip in whitespace
5. **Multi-line support**: Already supported, no changes needed

### Example: Adding a Built-in Operator

To add a built-in modulo operator `%`:

1. Add a `Mod` variant to `BinOp` (in `ast.rs`) with its `Display` spelling.
2. Map `"%"` to `BinOp::Mod` in `classify_operator()` (in `parser.rs`).
3. Give it a fixity in `builtin_fixity()` (in `fixity.rs`), for example infixl 7 like `*` and `/`.
4. Type, evaluate and elaborate it like the other arithmetic operators.

A user-defined operator needs none of this: `infixl 7 %%;` followed by
`let (%%) = fun a -> fun b -> a - (a / b) * b;` is enough.

## Summary

The parser module provides:

✅ **Language support** across ParLang's core constructs  
✅ **Correct operator precedence** through parser hierarchy  
✅ **Flexible whitespace handling** for user convenience  
✅ **Keyword protection** preventing misuse as identifiers  
✅ **Error handling** with descriptive messages  
✅ **Unit-tested**  
✅ **Extensible design** for future language features  

The parser successfully transforms textual source code into a typed AST suitable for evaluation, forming the critical bridge between user input and program execution.
