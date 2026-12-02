# AST Module Documentation

## Overview

The `ast.rs` module defines the Abstract Syntax Tree (AST) data structures for ParLang. The AST represents the structure of ParLang programs in a tree format that can be traversed and evaluated.

**Location**: `crates/parlang/src/ast.rs`  
**Key Exports**: `Expr`, `BinOp`, `Literal`, `Pattern`, `TypeExpr`, `TypeAnnotation`, `Decl`, `Program`

## Purpose

The AST module serves as the intermediate representation between the parser and the evaluator. It provides:

1. **Type-safe representation** of ParLang programs
2. **Pattern matching** support for evaluation and transformation
3. **Display formatting** for debugging and error messages
4. **Immutable data structures** for safe manipulation

## Data Structures

### Expression Type (`Expr`)

The `Expr` enum represents all possible expressions in ParLang:

```rust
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

    /// Load expression: load "filepath" in e
    Load(String, Box<Expr>),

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
```

#### Expression Variants

```mermaid
classDiagram
    class Expr {
        <<enumeration>>
        Int(i64)
        Bool(bool)
        Var(String)
        BinOp(BinOp, Box~Expr~, Box~Expr~)
        If(Box~Expr~, Box~Expr~, Box~Expr~)
        Let(String, Option~TypeAnnotation~, Box~Expr~, Box~Expr~)
        Fun(String, Option~TypeAnnotation~, Box~Expr~)
        App(Box~Expr~, Box~Expr~)
    }
    
    class BinOp {
        <<enumeration>>
        Add
        Sub
        Mul
        Div
        Eq
        Neq
        Lt
        Le
        Gt
        Ge
    }
    
    Expr --> BinOp : uses
```

##### 1. `Int(i64)` - Integer Literal

Represents integer values.

**Syntax**: `42`, `-10`, `0`

**Example AST**:
```rust
Expr::Int(42)
Expr::Int(-10)
```

##### 2. `Bool(bool)` - Boolean Literal

Represents boolean values.

**Syntax**: `true`, `false`

**Example AST**:
```rust
Expr::Bool(true)
Expr::Bool(false)
```

##### 3. `Var(String)` - Variable Reference

Represents a reference to a variable by name.

**Syntax**: `x`, `foo`, `my_var`

**Example AST**:
```rust
Expr::Var("x".to_string())
Expr::Var("counter".to_string())
```

**Notes**:
- Variable names must start with a letter
- Can contain letters, numbers, and underscores
- Cannot be keywords (`let`, `in`, `if`, `then`, `else`, `fun`, `true`, `false`, `load`, `rec`, `match`, `with`, `type`, `data`, `class`, `instance`, `where`, `do`, `infix`, `infixl`, `infixr`)
- A user-defined operator such as `<+>` is an ordinary `Var` name: `a <+> b` is `App(App(Var("<+>"), a), b)`, and a top-level fixity declaration is `Decl::Fixity { assoc, prec, ops }` (ignored after parsing)

##### 4. `BinOp(BinOp, Box<Expr>, Box<Expr>)` - Binary Operation

Represents operations between two expressions.

**Syntax**: `e1 + e2`, `e1 * e2`, `e1 == e2`, etc.

**Example AST**:
```rust
// 1 + 2
Expr::BinOp(
    BinOp::Add,
    Box::new(Expr::Int(1)),
    Box::new(Expr::Int(2))
)

// x * (y + 1)
Expr::BinOp(
    BinOp::Mul,
    Box::new(Expr::Var("x".to_string())),
    Box::new(Expr::BinOp(
        BinOp::Add,
        Box::new(Expr::Var("y".to_string())),
        Box::new(Expr::Int(1))
    ))
)
```

##### 5. `If(Box<Expr>, Box<Expr>, Box<Expr>)` - Conditional Expression

Represents if-then-else conditional expressions.

**Syntax**: `if <condition> then <then-expr> else <else-expr>`

**Example AST**:
```rust
// if x > 0 then 1 else -1
Expr::If(
    Box::new(Expr::BinOp(
        BinOp::Gt,
        Box::new(Expr::Var("x".to_string())),
        Box::new(Expr::Int(0))
    )),
    Box::new(Expr::Int(1)),
    Box::new(Expr::Int(-1))
)
```

**Structure**:
- **First**: Condition expression (must evaluate to boolean)
- **Second**: Then-branch expression
- **Third**: Else-branch expression

##### 6. `Let(String, Option<TypeAnnotation>, Box<Expr>, Box<Expr>)` - Let Binding

Represents local variable binding.

**Syntax**: `let <name> [: <type>] = <value> in <body>`

**Example AST**:
```rust
// let x = 42 in x + 1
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

**Structure**:
- **First**: Variable name (String)
- **Second**: Optional type annotation (`Option<TypeAnnotation>`, `None` when unannotated)
- **Third**: Value expression
- **Fourth**: Body expression (where the variable is in scope)

##### 7. `Fun(String, Option<TypeAnnotation>, Box<Expr>)` - Function Definition

Represents anonymous function (lambda) definitions.

**Syntax**: `fun <param> -> <body>` or `fun (<param> : <type>) -> <body>`

**Example AST**:
```rust
// fun x -> x + 1
Expr::Fun(
    "x".to_string(),
    None,
    Box::new(Expr::BinOp(
        BinOp::Add,
        Box::new(Expr::Var("x".to_string())),
        Box::new(Expr::Int(1))
    ))
)

// fun x -> fun y -> x + y (curried)
Expr::Fun(
    "x".to_string(),
    None,
    Box::new(Expr::Fun(
        "y".to_string(),
        None,
        Box::new(Expr::BinOp(
            BinOp::Add,
            Box::new(Expr::Var("x".to_string())),
            Box::new(Expr::Var("y".to_string()))
        ))
    ))
)
```

**Structure**:
- **First**: Parameter name (String)
- **Second**: Optional type annotation (`Option<TypeAnnotation>`, `None` when unannotated)
- **Third**: Function body expression

**Notes**:
- Functions take exactly one parameter
- Multi-parameter functions use currying
- Functions capture their environment (closures)

##### 8. `App(Box<Expr>, Box<Expr>)` - Function Application

Represents function call/application.

**Syntax**: `<function> <argument>`

**Example AST**:
```rust
// f 42
Expr::App(
    Box::new(Expr::Var("f".to_string())),
    Box::new(Expr::Int(42))
)

// f x y (parsed as (f x) y)
Expr::App(
    Box::new(Expr::App(
        Box::new(Expr::Var("f".to_string())),
        Box::new(Expr::Var("x".to_string()))
    )),
    Box::new(Expr::Var("y".to_string()))
)
```

**Structure**:
- **First**: Function expression
- **Second**: Argument expression

**Notes**:
- Application is left-associative: `f x y` = `(f x) y`
- Both function and argument can be arbitrary expressions

##### 9. `Load(String, Box<Expr>)` - Load Library

Represents loading and importing definitions from a library file.

**Syntax**: `load "<filepath>" in <body>`

**Example AST**:
```rust
// load "examples/stdlib.par" in double 21
Expr::Load(
    "examples/stdlib.par".to_string(),
    Box::new(Expr::App(
        Box::new(Expr::Var("double".to_string())),
        Box::new(Expr::Int(21))
    ))
)
```

**Structure**:
- **First**: File path (String)
- **Second**: Body expression evaluated with loaded bindings

**Notes**:
- Library files are parsed and their bindings are extracted
- Bindings from the library extend the current environment
- Libraries can load other libraries (nested loads)

##### 10. `Program { decls: Vec<Decl>, body: Option<Expr> }` - Top-Level Declarations

Represents a complete program: zero or more semicolon-terminated top-level
declarations followed by an optional trailing expression.

**Syntax**: `let x = e1; let y = e2; x + y`

**Example AST**:
```rust
// let x = 42; let y = 10; x + y
Program {
    decls: vec![
        Decl::Let { name: "x".to_string(), ty_ann: None, value: Expr::Int(42), doc: None },
        Decl::Let { name: "y".to_string(), ty_ann: None, value: Expr::Int(10), doc: None },
    ],
    body: Some(Expr::BinOp(
        BinOp::Add,
        Box::new(Expr::Var("x".to_string())),
        Box::new(Expr::Var("y".to_string()))
    )),
}
```

**Structure**:
- **`decls`**: `Decl::Let` bindings, each with a name, optional type annotation, value, and reserved documentation field
- **`body`**: Optional trailing expression

**Notes**:
- Declarations are checked and evaluated left to right, so each can reference earlier declarations
- Top-level declarations are direct `Program` structure, not syntactic sugar for nested `let ... in` expressions
- A program with no trailing expression evaluates to `0`

##### 11. `Rec(String, Box<Expr>)` - Recursive Function

Represents a named recursive function that can reference itself.

**Syntax**: `rec <name> -> <body>`

**Example AST**:
```rust
// rec factorial -> fun n -> if n == 0 then 1 else n * factorial (n - 1)
Expr::Rec(
    "factorial".to_string(),
    Box::new(Expr::Fun(
        "n".to_string(),
        None,
        Box::new(Expr::If(
            Box::new(Expr::BinOp(
                BinOp::Eq,
                Box::new(Expr::Var("n".to_string())),
                Box::new(Expr::Int(0))
            )),
            Box::new(Expr::Int(1)),
            Box::new(Expr::BinOp(
                BinOp::Mul,
                Box::new(Expr::Var("n".to_string())),
                Box::new(Expr::App(
                    Box::new(Expr::Var("factorial".to_string())),
                    Box::new(Expr::BinOp(
                        BinOp::Sub,
                        Box::new(Expr::Var("n".to_string())),
                        Box::new(Expr::Int(1))
                    ))
                ))
            ))
        ))
    ))
)
```

**Structure**:
- **First**: Function name (String) - used for self-reference
- **Second**: Function body (typically a `Fun` expression)

**Notes**:
- The body must be a function definition
- The function name is bound within its own body, enabling recursion
- Tail call optimization is applied for tail-recursive patterns
- Allows expressing algorithms that require self-reference

### Binary Operators (`BinOp`)

```rust
pub enum BinOp {
    Add,  // +   Addition
    Sub,  // -   Subtraction
    Mul,  // *   Multiplication
    Div,  // /   Division
    Eq,   // ==  Equality
    Neq,  // !=  Inequality
    Lt,   // <   Less than
    Le,   // <=  Less than or equal
    Gt,   // >   Greater than
    Ge,   // >=  Greater than or equal
}
```

#### Operator Categories

```mermaid
graph TB
    subgraph "Arithmetic Operators"
        ADD[Add +]
        SUB[Sub -]
        MUL[Mul *]
        DIV[Div /]
    end
    
    subgraph "Comparison Operators"
        EQ[Eq ==]
        NEQ[Neq !=]
        LT[Lt <]
        LE[Le <=]
        GT[Gt >]
        GE[Ge >=]
    end
    
    subgraph "Type Requirements"
        ARITH_REQ[Both operands: Int<br/>Result: Int]
        CMP_REQ[Both operands: Int or Bool<br/>Result: Bool]
    end
    
    ADD --> ARITH_REQ
    SUB --> ARITH_REQ
    MUL --> ARITH_REQ
    DIV --> ARITH_REQ
    
    EQ --> CMP_REQ
    NEQ --> CMP_REQ
    LT --> CMP_REQ
    LE --> CMP_REQ
    GT --> CMP_REQ
    GE --> CMP_REQ
```

#### Arithmetic Operators

| Operator | Name | Type Signature | Example |
|----------|------|----------------|---------|
| `Add` | Addition | `Int → Int → Int` | `1 + 2` = `3` |
| `Sub` | Subtraction | `Int → Int → Int` | `10 - 3` = `7` |
| `Mul` | Multiplication | `Int → Int → Int` | `6 * 7` = `42` |
| `Div` | Division | `Int → Int → Int` | `10 / 2` = `5` |

**Special Cases**:
- Division by zero results in `EvalError::DivisionByZero`
- Integer division (truncates towards zero)

#### Comparison Operators

| Operator | Name | Type Signature | Example |
|----------|------|----------------|---------|
| `Eq` | Equality | `Int → Int → Bool` or `Bool → Bool → Bool` | `5 == 5` = `true` |
| `Neq` | Inequality | `Int → Int → Bool` or `Bool → Bool → Bool` | `5 != 3` = `true` |
| `Lt` | Less than | `Int → Int → Bool` | `3 < 5` = `true` |
| `Le` | Less or equal | `Int → Int → Bool` | `5 <= 5` = `true` |
| `Gt` | Greater than | `Int → Int → Bool` | `5 > 3` = `true` |
| `Ge` | Greater or equal | `Int → Int → Bool` | `5 >= 5` = `true` |

**Notes**:
- Comparison operators for integers: all 6 operators
- Comparison operators for booleans: only `Eq` and `Neq`
- Mixing types in comparisons results in `EvalError::TypeError`

## AST Construction Examples

### Simple Expression

```rust
// Source: 42
let ast = Expr::Int(42);
```

### Arithmetic Expression

```rust
// Source: 1 + 2 * 3
// Parsed as: 1 + (2 * 3)
let ast = Expr::BinOp(
    BinOp::Add,
    Box::new(Expr::Int(1)),
    Box::new(Expr::BinOp(
        BinOp::Mul,
        Box::new(Expr::Int(2)),
        Box::new(Expr::Int(3))
    ))
);
```

### Let Binding

```rust
// Source: let x = 42 in x + 1
let ast = Expr::Let(
    "x".to_string(),
    None,
    Box::new(Expr::Int(42)),
    Box::new(Expr::BinOp(
        BinOp::Add,
        Box::new(Expr::Var("x".to_string())),
        Box::new(Expr::Int(1))
    ))
);
```

### Function Definition and Application

```rust
// Source: (fun x -> x + 1) 41
let ast = Expr::App(
    Box::new(Expr::Fun(
        "x".to_string(),
        None,
        Box::new(Expr::BinOp(
            BinOp::Add,
            Box::new(Expr::Var("x".to_string())),
            Box::new(Expr::Int(1))
        ))
    )),
    Box::new(Expr::Int(41))
);
```

### Complex Nested Expression

```rust
// Source: let double = fun x -> x + x in double 21
let ast = Expr::Let(
    "double".to_string(),
    None,
    Box::new(Expr::Fun(
        "x".to_string(),
        None,
        Box::new(Expr::BinOp(
            BinOp::Add,
            Box::new(Expr::Var("x".to_string())),
            Box::new(Expr::Var("x".to_string()))
        ))
    )),
    Box::new(Expr::App(
        Box::new(Expr::Var("double".to_string())),
        Box::new(Expr::Int(21))
    ))
);
```

## AST Visualization

### Expression Tree Example

For the expression: `let x = 5 in if x > 3 then x * 2 else 0`

```mermaid
graph TD
    LET[Let: x]
    LET --> VAL[Value: Int 5]
    LET --> BODY[Body: If]
    
    BODY --> COND[Condition: BinOp Gt]
    BODY --> THEN[Then: BinOp Mul]
    BODY --> ELSE[Else: Int 0]
    
    COND --> VAR1[Var: x]
    COND --> INT3[Int: 3]
    
    THEN --> VAR2[Var: x]
    THEN --> INT2[Int: 2]
```

### Curried Function Tree

For the expression: `fun x -> fun y -> x + y`

```mermaid
graph TD
    FUN1[Fun: param=x]
    FUN1 --> FUN2[Fun: param=y]
    FUN2 --> BINOP[BinOp: Add]
    BINOP --> VARX[Var: x]
    BINOP --> VARY[Var: y]
```

## Display Trait Implementation

The `Expr` and `BinOp` types implement the `Display` trait for human-readable output.
Each arm prints its expression in source-like syntax, and most compound expressions (binary operations, conditionals, `let`, `fun`, application) are wrapped in parentheses. The annotated-lambda arm, for example, writes the parameter in the parenthesised binder form that the parser accepts:

```rust
write!(f, "(fun ({param} : {ty}) -> {body})")
```

Unannotated lambdas and `let` bindings use the same shapes without the `: type` part (`(fun x -> x)`, `(let x = 42 in x)`), and an annotated `let` prints as `(let x : Int = 42 in x)`. Integer, boolean and float literals and variables print bare. The impl has one arm per `Expr` variant (20 in total); char literals, records and type definitions are delegated to the helpers `fmt_char_literal`, `fmt_record` and `fmt_type_def`. See `impl fmt::Display for Expr` in `crates/parlang/src/ast.rs`.

### Display Examples

| AST | Display Output |
|-----|----------------|
| `Expr::Int(42)` | `42` |
| `Expr::Bool(true)` | `true` |
| `Expr::Var("x".to_string())` | `x` |
| `BinOp(Add, Int(1), Int(2))` | `(1 + 2)` |
| `If(Bool(true), Int(1), Int(2))` | `(if true then 1 else 2)` |
| `Let("x", Int(42), Var("x"))` | `(let x = 42 in x)` |
| `Fun("x", Var("x"))` | `(fun x -> x)` |
| `App(Var("f"), Int(42))` | `(f 42)` |

## Traits and Derivations

The AST types derive several useful traits:

```rust
#[derive(Debug, Clone, PartialEq)]
pub enum Expr { ... }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp { ... }
```

### Trait Purposes

| Trait | Purpose | Usage |
|-------|---------|-------|
| `Debug` | Debug formatting | Error messages, debugging |
| `Clone` | Deep copying | Creating modified ASTs, closures |
| `PartialEq` | Equality comparison | Testing, optimization |
| `Eq` | Full equivalence | `BinOp` is fully equivalent |
| `Copy` | Bitwise copy | `BinOp` is a simple enum |

## Design Considerations

### Why Use `Box<Expr>`?

Rust requires recursive types to have a known size. Since `Expr` variants contain other `Expr` values, we use `Box` to:
1. **Enable recursion**: `Box` has a fixed size (pointer)
2. **Heap allocation**: Store variable-sized trees on the heap
3. **Ownership**: Clear ownership semantics for tree nodes

### Memory Layout

```mermaid
graph LR
    subgraph "Stack"
        EXPR[Expr enum<br/>discriminant + pointer]
    end
    
    subgraph "Heap"
        CHILD1[Child Expr 1]
        CHILD2[Child Expr 2]
        CHILD3[Child Expr 3]
    end
    
    EXPR -->|Box pointer| CHILD1
    EXPR -->|Box pointer| CHILD2
    EXPR -->|Box pointer| CHILD3
```

### Immutability

The AST is designed to be immutable:
- **No mutation methods**: AST nodes cannot be changed after creation
- **Transformations create new trees**: Any modification creates a new AST
- **Safe sharing**: Immutable ASTs can be safely shared and cloned

## Testing

The AST module includes comprehensive unit tests:

### Test Categories

1. **Construction Tests**: Verify AST nodes can be created
2. **Equality Tests**: Verify structural equality
3. **Clone Tests**: Verify deep copying works correctly
4. **Display Tests**: Verify string representation
5. **Complex Expression Tests**: Verify nested structures

### Example Test

```rust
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
    assert_eq!(
        format!("{}", expr),
        "(let f = (fun x -> (x + 1)) in (f 41))"
    );
}
```

## Common Patterns

### Pattern Matching on Expressions

```rust
match expr {
    Expr::Int(n) => { /* handle integer */ }
    Expr::Bool(b) => { /* handle boolean */ }
    Expr::Var(name) => { /* handle variable */ }
    Expr::BinOp(op, left, right) => { /* handle operation */ }
    Expr::If(cond, then_br, else_br) => { /* handle conditional */ }
    Expr::Let(name, _, value, body) => { /* handle let binding */ }
    Expr::Fun(param, _, body) => { /* handle function */ }
    Expr::App(func, arg) => { /* handle application */ }
}
```

### Recursive Traversal

This is abbreviated illustrative pseudocode.

```rust
fn count_nodes(expr: &Expr) -> usize {
    match expr {
        Expr::Int(_) | Expr::Bool(_) | Expr::Var(_) => 1,
        Expr::BinOp(_, left, right) => 1 + count_nodes(left) + count_nodes(right),
        Expr::If(cond, then_br, else_br) => {
            1 + count_nodes(cond) + count_nodes(then_br) + count_nodes(else_br)
        }
        Expr::Let(_, _, value, body) => 1 + count_nodes(value) + count_nodes(body),
        Expr::Fun(_, _, body) => 1 + count_nodes(body),
        Expr::App(func, arg) => 1 + count_nodes(func) + count_nodes(arg),
    }
}
```

## Summary

The AST module provides:

✅ **Type-safe representation** of ParLang programs  
✅ **Expression types** for ParLang's core language features  
✅ **Pattern matching support** for easy manipulation  
✅ **Display formatting** for debugging  
✅ **Immutable design** for safety  
✅ **Unit-tested**  

The AST serves as the foundation for both parsing (parser produces AST) and evaluation (evaluator consumes AST), making it the central data structure of the ParLang interpreter.
