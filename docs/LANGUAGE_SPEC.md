# ParLang Language Specification

- **Version:** 2.0
- **Last Updated:** 2026-12-05
- **Author:** ParLang Project

---

## Table of Contents

1. [Language Overview](#1-language-overview)
2. [Lexical Structure](#2-lexical-structure)
3. [Grammar](#3-grammar)
4. [Types](#4-types)
5. [Declarations](#5-declarations)
6. [Modules and the Prelude](#6-modules-and-the-prelude)
7. [Evaluation](#7-evaluation)
8. [Operators and Fixity](#8-operators-and-fixity)
9. [Scoping and Evaluation Order](#9-scoping-and-evaluation-order)
10. [Program Output](#10-program-output)
11. [Errors](#11-errors)
12. [Diagrams](#12-diagrams)
- [Appendix A: Examples](#appendix-a-examples)
- [Appendix B: Comparison with Similar Languages](#appendix-b-comparison-with-similar-languages)
- [Appendix C: Revision History](#appendix-c-revision-history)

## 1. Language Overview

ParLang is a small, strict, statically typed functional language in
the ML family. A program is one expression. Before it, the program may
declare imports, data types, type aliases, type classes, instances,
fixities and top-level bindings. This document defines the surface
language as the reference implementation accepts it.

### 1.1 Design goals

- **Small core.** A few expression forms (bindings, functions,
  conditionals, pattern matching and application) cover the whole
  language. Most other features are sugar for them.
- **Static safety.** Every program is type checked with Hindley-Milner
  inference before it runs. Type annotations are optional. A program
  that does not type check never runs.
- **Predictable evaluation.** Evaluation is call-by-value and runs left
  to right. Self tail calls in `rec` functions run in constant
  evaluator depth (§7.5).
- **Explainability.** The implementation can dump each stage: the
  syntax tree, the typed tree and the elaborated Core term. This lets
  readers follow a program from text to value.

### 1.2 A first program

This program is `crates/parlang/examples/factorial.par`:

```parlang
let factorial = rec f -> fun n ->
    if n == 0
    then 1
    else n * f (n - 1)
in factorial 10
```

Running it prints:

```
3628800
```

### 1.3 How a program runs

A program goes through these stages in order:

1. **Parse.** The source text becomes a syntax tree (§2, §3). Operator
   chains are resolved by fixity during parsing (§8).
2. **Link.** The `import` declarations are resolved and loaded. The
   implicit prelude is added as the lowest-priority scope (§6).
3. **Type check.** Hindley-Milner inference infers a type for every
   binding and for the body. Instances are resolved, and every `match`
   is checked for exhaustiveness (§4). A type error stops the program.
4. **Evaluate.** By default, the surface tree-walking evaluator runs
   the program (§7). With `--core`, the program is first elaborated
   into the Core IR, and the Core machine evaluates it. Both paths
   give the same result.
5. **Print.** The value of the body is printed as its `show` text
   (§10).

### 1.4 Feature summary

- First-class functions, currying and closures
- `let` bindings, `rec` for recursive functions, and top-level
  declarations
- Integers (`Int`, 64-bit, overflow-checked), `Float`, `Bool`, `Char`,
  unit `()`, and strings as `List Char`
- Tuples with positional projection, and records with field access
- Algebraic data types with type parameters, plus type aliases
- Pattern matching with a static exhaustiveness check
- Hindley-Milner type inference with optional annotations
- Single-parameter type classes with superclasses and constructor
  classes, and `deriving (Eq, Ord, Show)`
- `do` notation over any `Monad` instance
- User-defined infix operators with fixity declarations, operator
  sections and backtick infix
- A module system with selective, hiding, aliased and qualified
  imports, export lists and an implicit prelude

## 2. Lexical Structure

### 2.1 Character set and encoding

Source files are UTF-8 text. Keywords, operators and punctuation are
ASCII. Identifiers start with a letter. Character and string literals
may contain any Unicode scalar value.

### 2.2 Comments

A line comment starts with `--` and runs to the end of the line. A
block comment starts with `{-` and ends with `-}`. Block comments nest,
so every `{-` needs its own matching `-}`. An unterminated block
comment is a parse error. The parser treats comments as whitespace.

```parlang
-- a line comment
{- a block comment {- nested -} still a comment -}
1 + 2
```

The sequence `--` always starts a comment. It is never an operator or
part of one.

### 2.3 Whitespace and layout

Spaces, tabs and newlines only separate tokens. Indentation has no
meaning: ParLang has no layout rule. Every top-level declaration ends
with `;` (§5). Inside `do { ... }`, statements are separated by `;`
(§3).

### 2.4 Identifiers

An identifier is a letter followed by any number of letters, digits
and underscores.

- **Value names** start with a lowercase letter and name variables,
  functions, record fields and class methods (`x`, `fold_left`,
  `map2`).
- **Constructor, type and class names** start with an uppercase letter
  (`Cons`, `Option`, `Functor`).
- **Qualified names** have the form `M.x` or `M.C`. `M` is a module
  alias introduced by an import (§6).

The parser makes internal names that start with `$`. Source programs
cannot write such names, because `$` cannot start an identifier.

### 2.5 Keywords and contextual words

These keywords are reserved and can never be identifiers:

```
let      in       if       then     else     fun
true     false    rec      match    with     type
data     class    instance where    do       infix
infixl   infixr   import   module
```

The words `qualified`, `hiding`, `as` and `deriving` are special only
in imports (§6) and in `data` declarations (§5). Everywhere else they
are ordinary identifiers.

### 2.6 Literals

| Literal | Examples | Type |
|---------|----------|------|
| Integer | `0`, `42`, `-7` | `Int` |
| Float | `3.14`, `-0.5` | `Float` |
| Boolean | `true`, `false` | `Bool` |
| Character | `'a'`, `'\n'` | `Char` |
| String | `"hi"`, `""` | `List Char` |
| Unit | `()` | `()` |

- **Integers** are one or more decimal digits. They must fit in a
  signed 64-bit integer. A literal that is too large is a parse error.
  The most negative `Int` cannot be written as a literal, because the
  magnitude is read before the sign.
- **Floats** are digits, then `.`, then at least one more digit. Both
  parts are required, so `1.` and `.5` are not floats. Exponents are
  not supported.
- **Signs.** A `-` placed directly before a digit belongs to the
  numeric literal. ParLang has no unary minus operator. So `x-1` is
  `x` applied to the literal `-1`, and a subtraction must be written
  `x - 1`.
- **Character literals** are one character or one escape between
  single quotes. Allowed escapes: `\n`, `\t`, `\r`, `\\`, `\'` and
  `\"`.
- **String literals** are characters or escapes between double
  quotes. They allow the same escapes as character literals, plus
  `\0`. A string is sugar for a list of characters, built with the
  prelude constructors: `"ab"` means `Cons 'a' (Cons 'b' Nil)`, and
  `""` means `Nil`.
- **Import paths** in `import "path"` are written in double quotes.
  They are raw text: escape sequences are not processed.

### 2.7 Operators

These built-in operators are written as:

```
+   -   *   /   ==  !=  <   <=  >   >=
```

A user-defined operator is one or more of these characters:

```
! # $ % & * + / < = > ? @ \ ^ | ~ : -
```

The longest possible run of these characters forms one operator
(maximal munch), with two exceptions for `-`:

- A `-` followed by a digit starts a numeric literal instead: `x <-1`
  lexes as `<` followed by `-1`.
- A `-` followed by another `-` starts a comment.

The character `.` is never part of an operator, because it introduces
qualified names and projections.

These spellings are reserved for the syntax itself. They are never
operators, operator values or binding names:

```
=   ->   <-   =>   |   :   \   @   ~
```

Every spelling that starts with `:` is also reserved, kept for future
constructor operators.

Writing a name in backticks turns it into an infix operator:
``a `f` b`` means `f a b`. Writing an operator in parentheses turns it
into an ordinary value: `(+)` is a function of two arguments. Sections
fix one operand: `(+ 1)` and `(10 -)`. Section 8 defines fixities and
sections.

### 2.8 Delimiters and punctuation

| Token | Use |
|-------|-----|
| `(` `)` | grouping, tuples, unit, operator values, sections |
| `{` `}` | records, record patterns, `do` blocks, class and instance bodies |
| `,` | separates tuple, record, import/export and context items |
| `;` | ends declarations; separates `do` statements and class methods |
| `.` | qualified names, field access, tuple projection |
| `` ` `` | backtick infix application |
| `_` | wildcard pattern |
| `=` `->` `<-` `=>` `\|` `:` | reserved syntax (§3) |

## 3. Grammar

This section gives the concrete syntax of ParLang. It follows the
combinator parser in `crates/parlang/src/parser.rs`. Lexical tokens
(identifiers, literals, operator spellings, comments) are defined in
§2. Whitespace and comments may appear between any two tokens.

### 3.1 Notation

The grammar uses a compact EBNF:

```
name ::= ...        production
"text"              terminal, written literally
A B                 sequence
A | B               alternative
[ A ]               optional (zero or one)
{ A }               repetition (zero or more)
{ A }+              repetition (one or more)
( A )               grouping
```

The nonterminals `ident` (an identifier that is not a keyword; value
names start with a lower-case letter by convention),
`Upper` (identifier starting with an upper-case letter), `op` (a
symbolic operator that is not reserved), `int`, `float`, `char`,
`string` and `digit` are lexical classes from §2. Where the parser
tries alternatives in a fixed order, the grammar lists them in that
order.

### 3.2 Programs and Declarations

A program is an optional module header, then imports, then top-level
declarations, then an optional body expression. Every header, import
and declaration ends with `;`.

```
program     ::= [ module_hdr ] { import } { top_decl } [ expr ]

module_hdr  ::= "module" "(" [ export { "," export } ] ")" ";"
export      ::= "module" Upper
              | qual_item
              | item
qual_item   ::= Upper "." Upper [ members ]
              | Upper "." ident
              | "(" Upper "." op ")"
item        ::= Upper [ members ]
              | binder
members     ::= "(" ".." ")"
              | "(" [ member { "," member } ] ")"
member      ::= Upper | binder

import      ::= "import" import_head [ import_list ] ";"
import_head ::= "qualified" string "as" Upper
              | string [ "as" Upper ]
import_list ::= "hiding" "(" [ item { "," item } ] ")"
              | "(" [ item { "," item } ] ")"

binder      ::= ident | "(" op ")"
qualifier   ::= Upper "."          -- no space before or after "."
```

A qualified import must have an alias. An empty member list `T()`
means the same as the bare name `T`. `qualified`, `hiding`, `as` and
`deriving` are contextual words (§2), not keywords.

```
top_decl    ::= let_decl | data_decl | alias_decl
              | class_decl | instance_decl | fixity_decl

let_decl    ::= "let" binder [ ":" type ] "=" expr ";"

data_decl   ::= data_head [ deriving ] ";"
data_head   ::= "data" Upper { tyvar } "=" ctor_def { "|" ctor_def }
ctor_def    ::= Upper { field_type }
deriving    ::= "deriving" class_name
              | "deriving" "(" class_name { "," class_name } ")"
class_name  ::= [ qualifier ] Upper

alias_decl  ::= "type" ident "=" alias_type ";"

class_decl  ::= "class" [ context "=>" ] Upper tyvar "where"
                "{" [ sig { ";" sig } [ ";" ] ] "}" ";"
sig         ::= binder ":" type

instance_decl
            ::= "instance" [ context "=>" ] class_name field_type
                "where" "{" [ meth { ";" meth } [ ";" ] ] "}" ";"
meth        ::= binder "=" expr

context     ::= constraint
              | "(" constraint { "," constraint } ")"
constraint  ::= class_name tyvar

fixity_decl ::= ( "infixl" | "infixr" | "infix" ) digit
                fix_op { "," fix_op } ";"
fix_op      ::= op | "`" ident "`"
```

Notes:

- `tyvar` is a lower-case identifier that is not a keyword.
- A `deriving` clause is allowed only on a top-level `data`
  declaration. The expression form of `data` (§3.3) has none.
- Only user-defined operators can be bound by `binder` or named in a
  fixity declaration. The ten built-in operators (§8) cannot be
  rebound.
- The fixity precedence is exactly one digit, 0 to 9. An operator may
  appear only once in one fixity declaration.
- The instance head is a single `field_type` (§3.5). The type checker
  restricts its shape (§5).

### 3.3 Expressions

```
expr       ::= app_expr { infix_op app_expr }

infix_op   ::= op
             | Upper "." op
             | "`" [ qualifier ] ident "`"

app_expr   ::= proj_expr { proj_expr }
proj_expr  ::= primary { "." ( { digit }+ | ident ) }

primary    ::= data_head "in" expr
             | "type" ident "=" alias_type "in" expr
             | "let" binder [ ":" type ] "=" expr "in" expr
             | "if" expr "then" expr "else" expr
             | "match" expr "with" { "|" pattern "->" expr }+
             | "rec" ident "->" expr
             | "fun" fun_param "->" expr
             | "do" "{" do_stmt { ";" do_stmt } [ ";" ] "}"
             | atom

fun_param  ::= ident
             | "(" ident ":" type ")"

do_stmt    ::= ident "<-" expr
             | "let" ident [ ":" type ] "=" expr
             | expr

atom       ::= "true" | "false" | string | char | float | int
             | "{" [ field { "," field } ] "}"
             | qualifier ident
             | qualifier Upper
             | Upper
             | ident
             | "(" ( op | Upper "." op ) ")"
             | paren

field      ::= ident ":" expr

paren      ::= "(" ")"
             | "(" expr ")"
             | "(" expr { "," expr }+ ")"
             | "(" app_expr { infix_op app_expr } infix_op ")"
             | "(" infix_op app_expr { infix_op app_expr } ")"
```

The expression forms are:

- **Infix chains.** The parser reads `expr` as a flat sequence of
  operands and operators. It then resolves the sequence into a tree
  from the fixity table in force (§8). Mixing two non-associative
  operators of the same precedence, as in `1 < 2 < 3`, is a parse
  error.
- **Application** is juxtaposition and associates to the left. It
  binds tighter than every infix operator. If the head of an
  application is a constructor, the arguments become the
  constructor's payload (`Some 1`, `Cons 1 Nil`).
- **Projection.** `e.0`, `e.1`, ... select a tuple component and
  `e.x` selects a record field. Projection binds tighter than
  application, so `f r.x` means `f (r.x)`.
- **Operator values.** `(op)` is the operator as a curried
  function. For a built-in operator such as `(+)` this is
  `fun a -> fun b -> a + b`.
- **Sections.** `(e op)` means `fun y -> e op y` and `(op e)` means
  `fun y -> y op e`. The section operator must end up at the root of
  the resolved chain. Otherwise the section is a parse error, and you
  must add parentheses. `(- e)` is rejected with an error that
  suggests `(fun x -> x - e)`; `(-1)` is the literal minus one. A
  section cannot be a tuple element.
- **Parentheses.** `()` is the unit value, `(e)` groups, and
  `(e1, ..., en)` with n >= 2 builds a tuple.
- **Records.** `{x: 1, y: true}` builds a closed record. `{}` is the
  empty record.
- **Qualified names.** `M.f`, `M.Cons` and `M.++` refer to names that
  an import aliased as `M` provides (§6). No space is allowed around
  the dot.
- **`do` blocks.** A `do` block desugars from right to left.
  `x <- e; rest` becomes `bind e (fun x -> rest)`, a bare `e; rest`
  binds an anonymous name in the same way, and `let x = e; rest`
  becomes `let x = e in rest`. The last statement must be an
  expression. An empty block is a parse error.
- **Local types.** `data ... in e` and `type ... in e` declare a type
  whose scope is `e`.

`let`, `if`, `match`, `fun`, `rec` and `do` have no terminator, so
their final sub-expression extends as far to the right as possible.

### 3.4 Patterns

```
pattern  ::= "{" [ ident ":" pattern { "," ident ":" pattern } ] "}"
           | "(" [ pattern { "," pattern } ] ")"
           | "_"
           | "true" | "false"
           | char
           | [ "-" ] { digit }+
           | ctor { pat_atom }
           | ident

pat_atom ::= "_" | "true" | "false" | char | [ "-" ] { digit }+
           | "(" [ pattern { "," pattern } ] ")"
           | ctor
           | ident

ctor     ::= [ qualifier ] Upper
```

A constructor pattern takes its arguments in curried form, for
example `Cons x xs`. A nested constructor that has arguments must be
put in parentheses: `Cons x (Cons y rest)`. Inside a constructor
argument, `(p)` only groups. In an arm's top-level pattern, and in
tuple and record pattern elements, `(p)` is a one-element tuple
pattern, not grouping: write `p` without parentheses there. A
literal pattern can be an integer, a
Boolean or a character. Float and string literals cannot be patterns.

### 3.5 Types and Annotations

Type annotations appear on `let` bindings, on parenthesised `fun`
parameters, on `do` lets, in class method signatures, in constructor
fields and as instance heads.

```
type       ::= type_app [ "->" type ]
type_app   ::= ( [ qualifier ] Upper | tyvar ) { field_type }+
             | field_type
field_type ::= "(" type ")"
             | [ qualifier ] Upper
             | tyvar
```

- `->` associates to the right: `Int -> Int -> Bool` is
  `Int -> (Int -> Bool)`.
- Type application associates to the left. Its head can be a type
  constructor (`List Int`) or a type variable (`f a`, higher-kinded,
  see §4.1).
- In a constructor definition each field is a `field_type`. An
  applied field type must be put in parentheses:
  `Cons a (List a)`.
- A type alias right-hand side has the restricted form below. It
  covers `Int`, `Bool`, parenthesised types, arrows and other alias
  names:

```
alias_type ::= alias_atom [ "->" alias_type ]
alias_atom ::= "Int" | "Bool" | "(" alias_type ")" | ident
```

Class constraints are written only in class and instance contexts
(§3.2) as `C a` or `(C a, D b)` followed by `=>`. An annotation
cannot contain a constraint. Constraints are inferred (§4).

## 4. Types

### 4.1 Types and Type Schemes

```
τ ::= Int | Bool | Char | Float | ()
    | (τ1, ..., τn)                 n >= 2, tuple
    | {l1: τ1, ..., ln: τn}         closed record
    | T τ1 ... τn                   data type application
    | α                             type variable
    | α τ1 ... τn                   applied type variable
    | τ1 -> τ2                      function
σ ::= ∀α1 ... αn. C1 β1, ..., Ck βk => τ
```

- Records are closed. Two record types are equal only when they have
  the same field names and the same field types. Field order does not
  matter.
- There is no `String` type name: strings have type `List Char`
  (§6).
- A data type parameter can have a higher kind such as `* -> *`.
  This lets a class range over type constructors, as `Functor` does.
  Kinds are inferred and checked, and a mismatch is a kind error
  (see docs/adr/0012).
- A type scheme quantifies type variables and can carry class
  constraints. For example, an equality-based function gets the
  scheme `∀a. Eq a => a -> a -> Bool`.

### 4.2 Static Checking

Every program is type checked before it is evaluated. This holds in
file mode, in the REPL and for `--core`. The checker uses
Hindley-Milner inference (Algorithm W) extended with
single-parameter type classes. A program with a type error is never
run.

- **Let-polymorphism.** The checker generalises the type of a `let`
  (or top-level `let`) binding over the variables that are not free
  in the environment. Each use of the name gets a fresh instance.
  There is no value restriction.
- **Recursion.** `rec f -> e` gives `f` one fresh monomorphic type
  inside `e` and unifies that type with the type of `e`. Recursive
  uses therefore share one type. The `let` that binds the `rec`
  expression can generalise it afterwards.
- **Constraints.** When a class method or a comparison is used, the
  checker records a wanted constraint. At a `let` it generalises
  constraints over quantified variables into the scheme. A constraint
  on a variable that is neither quantified nor fixed by the
  environment is ambiguous. Class constraints are never defaulted.
  The one exception is program output (§10).

### 4.3 Typing Rules

The rules below cover the core of the system. Γ is the typing
environment, and `inst` and `gen` instantiate and generalise
schemes.

```
  x : σ ∈ Γ    τ = inst(σ)
  ------------------------            [T-VAR]
        Γ ⊢ x : τ

     Γ, x : τ1 ⊢ e : τ2
  ------------------------            [T-ABS]
  Γ ⊢ fun x -> e : τ1 -> τ2

  Γ ⊢ e1 : τ1 -> τ2    Γ ⊢ e2 : τ1
  --------------------------------    [T-APP]
          Γ ⊢ e1 e2 : τ2

  Γ ⊢ e1 : τ1    σ = gen(Γ, τ1)    Γ, x : σ ⊢ e2 : τ
  --------------------------------------------------  [T-LET]
            Γ ⊢ let x = e1 in e2 : τ

  Γ ⊢ e1 : Bool    Γ ⊢ e2 : τ    Γ ⊢ e3 : τ
  ------------------------------------------  [T-IF]
     Γ ⊢ if e1 then e2 else e3 : τ

  Γ ⊢ e1 : τ    Γ ⊢ e2 : τ    Eq τ
  --------------------------------    [T-EQ]   op in == !=
        Γ ⊢ e1 op e2 : Bool

  Γ ⊢ e1 : τ    Γ ⊢ e2 : τ    Ord τ
  ---------------------------------   [T-ORD]  op in < <= > >=
        Γ ⊢ e1 op e2 : Bool

  Γ ⊢ e1 : τ    Γ ⊢ e2 : τ    τ in {Int, Float}
  ---------------------------------------------  [T-ARITH]
        Γ ⊢ e1 op e2 : τ                  op in + - * /

  Γ ⊢ e : τ    for each i: Γ ⊢ pi : τ ⇒ Γi    Γ, Γi ⊢ ei : τ'
  arms p1 ... pn exhaustive for τ
  ------------------------------------------------------  [T-MATCH]
      Γ ⊢ match e with | p1 -> e1 ... | pn -> en : τ'
```

For [T-ARITH], both operands must have the same type, either `Int` or
`Float`. Arithmetic never mixes the two. If the operand type is still
an unresolved variable when the operator is checked, it is fixed to
`Int`. In [T-MATCH], `Γ ⊢ p : τ ⇒ Γi` means that pattern `p` matches
type `τ` and binds the variables in `Γi`.

### 4.4 Annotations and Type Aliases

An annotation `let x : T = e` or `fun (x : T) -> e` is unified with
the inferred type. A mismatch is a unification error. Type variables
in an annotation are ordinary variables and can be instantiated, so
an annotation can make a binding more specific. It cannot make a
binding more general than its definition.

`type T = τ` introduces an alias that is fully expanded during
checking, so `T` and `τ` are interchangeable. Cyclic top-level
aliases are an error. An alias cannot be used in a data constructor
field, and an alias cannot be an instance head.

```parlang
type IntFn = Int -> Int;
let inc : IntFn = fun x -> x + 1;
inc 41
```

This program prints `42`.

### 4.5 Exhaustiveness

Every `match` must be exhaustive. The checker uses a usefulness
algorithm on the typed patterns (`match_coverage.rs`). It knows the
full constructor sets of `Bool`, `()`, tuples, records and data
types. Integer and character literals never complete a match by
themselves, so a match on `Int` or `Char` needs a variable or `_`
arm. A non-exhaustive match is a type error. The error names one
pattern that is not covered, for instance:

```
Non-exhaustive match: missing false
```

### 4.6 Type Errors

Type errors fall into these categories:

- unbound variables and unknown constructors
- unification failures, including the occurs check, record field
  mismatches, and tuple or record projection errors
- constructor arity and type-constructor arity mismatches, and kind
  mismatches
- duplicate type, constructor, class or method names, and alias
  cycles
- class and instance errors: unknown class, invalid instance head or
  context, duplicate or overlapping instance, missing or unknown
  methods, method too specific, `deriving` that cannot be honoured
- missing instances (`NoInstance`) and ambiguous constraints
- non-exhaustive matches

§11 gives the exact message texts and the way the CLI reports them.

**End of Specification**
