# Types Module (`crates/parlang/src/types.rs`)

The Types module provides type representations for ParLang's Hindley-Milner type system.

## Overview

This module defines the data structures the type checker uses to represent types: base types (Int, Bool, Char, Float, Unit), function types, tuples, records, data types (`SumType`), type variables, applied type variables (`VarApp`), class constraints (`Constraint`) and type schemes (`TypeScheme`). Kinds are not defined here; the type checker uses `parlang_core::Kind`.

## Data Structures

### `Type` Enum

`Type` (`enum Type` in `crates/parlang/src/types.rs`) has eleven variants. In source order they are `Int`, `Bool`, `Char`, `Float`, `Unit`, `Fun(Box<Type>, Box<Type>)`, `Var(TypeVar)`, `Record(HashMap<String, Type>)`, `SumType(String, Vec<Type>)`, `Tuple(Vec<Type>)` and `VarApp(TypeVar, Vec<Type>)`.

**Variants:**
- `Int`: Represents 64-bit signed integer values (e.g., `42`, `-10`)
- `Bool`: Represents boolean values (`true`, `false`)
- `Char`: Represents single Unicode characters (e.g., `'a'`, `'\n'`)
- `Float`: Represents 64-bit floating point values (e.g., `3.14`, `-2.5`)
- `Unit`: Represents the empty tuple `()`
- `Fun(arg, ret)`: Represents function types where `arg` is the argument type and `ret` is the return type
- `Var(TypeVar)`: Represents a type variable used during type inference
- `Record(fields)`: Represents record types with named fields
- `SumType(name, args)`: Represents generic algebraic data types
- `Tuple(elements)`: Represents tuple types of arity two or more, displayed as `(Int, Bool)`; the empty tuple is `Unit`
- `VarApp(var, args)`: A type variable applied to one or more type arguments, such as `f a` in a constructor class; `apply_type_args` builds it and keeps applications flat

**Examples:**
```rust
Type::Int                                    // Int
Type::Bool                                   // Bool
Type::Float                                  // Float
Type::Fun(Box::new(Type::Int), 
          Box::new(Type::Bool))              // Int -> Bool
Type::Var(TypeVar(0))                        // t0 (type variable)
```

### `TypeVar` Struct

Represents a type variable:

```rust
pub struct TypeVar(pub usize);
```

Type variables are used during type inference to represent unknown types. They are identified by a unique integer.

**Properties:**
- Implements `PartialOrd` and `Ord` for ordering
- Implements `Hash` for use in collections
- Implements `Clone`, `PartialEq`, `Eq` for standard operations

### `TypeScheme` Struct

Represents a polymorphic type scheme (∀α.τ):

`TypeScheme` (`crates/parlang/src/types.rs`) has three public fields: `vars` (the quantified `TypeVar`s), `ty` (the `Type`) and `constraints` (the class constraints over the quantified variables, as a `Vec<Constraint>` sorted by rendering).

Type schemes allow us to express polymorphic types by quantifying over type variables.

**Examples:**
```rust
// Monomorphic: Int
TypeScheme::mono(Type::Int)

// Polymorphic: forall t0. t0 -> t0 (identity function)
TypeScheme::poly(
    vec![TypeVar(0)],
    Type::Fun(
        Box::new(Type::Var(TypeVar(0))),
        Box::new(Type::Var(TypeVar(0))),
    ),
)
```

### `Constraint` and `TypeScheme.constraints`

A `Constraint` records a typeclass-style predicate over type arguments:

```rust
pub struct Constraint {
    pub class: String,   // Class name, e.g. "Eq"
    pub args: Vec<Type>, // Type arguments the class applies to
}
```

`Constraint` implements `Display` as the class name followed by its arguments separated by spaces: `Eq t0`, `Pair t0 t1`.

`TypeScheme` carries a `constraints: Vec<Constraint>` field. It holds the class constraints of a scheme (M2.2, ADR 0013), which dictionary insertion consumes (ADR 0014). The type checker fills it: a class method gets a scheme constrained by its class (`class_method_scheme`), and `generalize_constrained` quantifies the constraints left on a generalised `let` binding. Only the `mono` and `poly` constructors below start with no constraints.

Constructors:
- `TypeScheme::mono(ty)`: a monomorphic scheme with no quantified variables and no constraints
- `TypeScheme::poly(vars, ty)`: a polymorphic scheme quantifying `vars`, with no constraints

When `constraints` is non-empty, `Display` prints the constraints before the type, separated from it by `=>`:

```rust
// forall t0. Eq t0 => t0
```

## Display Formatting

All types implement `Display` for human-readable output:

### Type Display

```rust
Type::Int                     // "Int"
Type::Bool                    // "Bool"
Type::Float                   // "Float"
Type::Char                    // "Char"
Type::Unit                    // "()"
Type::Var(TypeVar(0))         // "t0"
Type::Fun(Int, Bool)          // "Int -> Bool"
Type::Fun(Fun(Int, Bool),
          Bool)               // "(Int -> Bool) -> Bool"
```

Function arguments are parenthesized when they are themselves function types to maintain clarity. Type arguments are parenthesized when they are applied types or function types, so nested types print unambiguously: `List (Option Int)`, `Wrap Option Int`, `List (Int -> Int)`.

Records print their fields sorted by name, as `{x: Int, y: Bool}`. Tuples print as `(Int, Bool)`. A type variable prints as `t` followed by its number (`t0`), and an applied type variable prints its arguments after it, as `t0 Int`.

### TypeScheme Display

A scheme without quantified variables prints as its type. Otherwise it prints `forall`, the variables separated by commas, a dot, then any constraints followed by `=>`, then the type (`impl Display for TypeScheme` in `types.rs`):

```text
Int
forall t0. t0 -> t0
forall t0, t1. t0 -> t1
forall t0. Eq t0 => t0 -> t0 -> Bool
```

## Implementation Details

### Trait Implementations

`Type`, `TypeVar` and `TypeScheme` all derive:
- `Debug`: For debugging output
- `Clone`: For creating copies
- `PartialEq`: For equality comparison

Beyond that the derivations differ:
- `Eq`: derived for `Type` and `TypeVar`, but not `TypeScheme`
- `Hash`: derived for `TypeVar` only
- `PartialOrd`, `Ord`: derived for `TypeVar` only (used in generalization)
- `Display`: implemented for `Type`, `TypeScheme` and `Constraint`, but not `TypeVar`

`Constraint` derives `Debug`, `Clone`, `PartialEq` and `Eq`.

## Usage Examples

### Creating Types

```rust
use parlang::types::{Type, TypeVar, TypeScheme};

// Basic types
let int_type = Type::Int;
let bool_type = Type::Bool;
let float_type = Type::Float;
let char_type = Type::Char;

// Function type: Int -> Bool
let func_type = Type::Fun(
    Box::new(Type::Int),
    Box::new(Type::Bool),
);

// Type variable
let var_type = Type::Var(TypeVar(0));

// Polymorphic type scheme
let id_scheme = TypeScheme::poly(
    vec![TypeVar(0)],
    Type::Fun(
        Box::new(Type::Var(TypeVar(0))),
        Box::new(Type::Var(TypeVar(0))),
    ),
);
```

### Displaying Types

```rust
println!("{}", Type::Int);                              // "Int"
println!("{}", Type::Fun(
    Box::new(Type::Int),
    Box::new(Type::Bool),
));                                                     // "Int -> Bool"

let scheme = TypeScheme::poly(
    vec![TypeVar(0)],
    Type::Fun(
        Box::new(Type::Var(TypeVar(0))),
        Box::new(Type::Var(TypeVar(0))),
    ),
);
println!("{}", scheme);                                 // "forall t0. t0 -> t0"
```

## Type System Properties

The type representations support:

1. **Basic Types**: Int, Bool, Char, Float, and Unit for primitive values
2. **Function Types**: First-class function types with proper associativity
3. **Type Variables**: For representing unknown or polymorphic types
4. **Type Schemes**: For expressing polymorphic types with universal quantification
5. **Record Types**: Structured data with named fields
6. **Sum Types**: Algebraic data types with constructors
7. **Tuple Types**: Fixed-size products of two or more types
8. **Applied Type Variables**: `VarApp`, for constructor classes whose parameter takes type arguments
9. **Class Constraints**: `Constraint` values carried by type schemes

## Testing

The module includes comprehensive unit tests covering:
- Type equality and inequality
- Type variable ordering
- Function type construction
- Type scheme construction
- Display formatting for all type variants
- Edge cases (nested functions, multiple type variables, etc.)

Run tests with:
```bash
cargo test types::tests
```

## Related Modules

- **[Type Checker Module](MODULE_TYPECHECKER.md)**: Uses these types for inference
- **[Syntax Tree Guide](SYNTAX_TREE.md)**: Expressions that are type-checked
- **[Type System](TYPE_SYSTEM.md)**: The user-level guide to types and classes

## References

- Damas, Luis; Milner, Robin (1982). "Principal type-schemes for functional programs"
- Pierce, Benjamin C. "Types and Programming Languages" (2002)
