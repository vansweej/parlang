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
block comment starts with `{-` and ends with `-}`. Block comments nest
(up to the parser nesting limit of 1000 levels), so every `{-` needs its
own matching `-}`. An unterminated block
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
  numeric literal. Elsewhere, a `-` that starts an operand, at the
  start of an expression, after `(` or after an infix operator, is
  prefix negation and binds like binary `-` (`infixl 6`); it is never
  applied as an argument, so `f -x` is `f - x`. So `x-1` is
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
  must add parentheses. `(- e)` is prefix negation, not a section; to
  subtract `e`, write `(fun x -> x - e)`; `(-1)` is the literal minus one. A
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
             | "(" ")"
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
- `()` is the unit type, the type of the value `()`, in annotations
  and constructor fields. It cannot be an instance head. A data type
  named `Unit` is an ordinary user type.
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
aliases are an error. An alias used in a data constructor field is
expanded when the declaration is checked, so `data P = P Name` works
on both evaluators. Such an alias cannot be applied to type arguments,
and an alias cannot be an instance head.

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

## 5. Declarations

A program is a sequence of top-level declarations, each ended by `;`,
followed by an optional body expression (see §3). This section gives
the meaning of each kind of declaration. Fixity declarations are
covered in §8 and import declarations in §6.

### 5.1 Top-level let

```
let x = e;
let (op) = e;
```

A top-level `let` binds a name for all later declarations and for the
body. Its type is generalised with Hindley-Milner rules, so a
top-level function may be used at several types. A binding cannot see
itself. A recursive function is written with `rec`:

```parlang
let fact = rec f -> fun n -> if n == 0 then 1 else n * f (n - 1);
fact 5
```

The form `let (op) = e;` binds an operator symbol. The operator is then
usable both infix (`a op b`) and as a value (`(op)`). Its precedence is
`infixl 9` unless a fixity declaration says otherwise (see §8).

A later binding of the same name shadows the earlier one for the
declarations and body that follow it.

Function composition is written `f . g` and means `fun x -> f (g x)`. A
`.` is the composition operator only when whitespace comes immediately
after it, and in no other case: `f . g` and `f. g` compose, while `f.g`,
`f .g` and `r.x` are field accesses, `M.f` is a qualified name and `1.5`
is a float. Composition is `infixr 9`, so `f . g . h` is `f . (g . h)`
and `a + f . g` is `a + (f . g)`; this fixity cannot be redeclared, and
mixing `.` with an undeclared user operator such as `<+>` without
parentheses is a parse error. A `let`-bound composition is polymorphic
like any other `let`. The sections are `(. g)` and `(f . )`; the space
before `)` is required, and `(f.)` and `(.)` are syntax errors.
Composition exists only in the surface language, not in the Core term
syntax.

### 5.2 Algebraic data types

```
data T a1 .. an = C1 τ11 .. τ1k | ... | Cm τm1 .. τmj ;
```

A `data` declaration introduces a type constructor `T` with zero or
more type parameters and one or more constructors. Type names and
constructor names start with an uppercase letter. Each constructor is
a curried function from its field types to `T a1 .. an`; a constructor
without fields is a constant. Types may be recursive. Every type
variable in a field type, including the head of an applied variable
such as `f` in `(f a)`, must be one of the parameters `a1 .. an`; any
other variable is the type error `UndeclaredTypeVariable`.

Values of a data type are taken apart with `match` (see §7). Every
`match` must be exhaustive; a missing case is the type error
`NonExhaustiveMatch`.

```parlang
data Shape = Circle Int | Rect Int Int;
let area = fun s -> (match s with
  | Circle r -> 3 * r * r
  | Rect w h -> w * h);
area (Rect 2 5) + area (Circle 1)
```

This prints `13`.

A data declaration may also appear inside an expression, written
`data ... in e`; its type and constructors are then in scope only in
`e`. A `deriving` clause (see §5.7) is allowed only on top-level data
declarations.

The built-in type `data Ordering = LT | EQ | GT` is always in scope.
`List` and `Option` come from the prelude (see §6.6).

### 5.3 Type aliases

```
type T = τ ;
```

A type alias gives a new name to an existing type. The alias and the
type it names are interchangeable everywhere; the alias introduces no
new type and no constructors. Like `data`, an alias may also be
declared at expression level as `type T = τ in e`.

### 5.4 Tuples and records

Tuples are written `(e1, e2, ..., en)` with `n >= 2`; `()` is the unit
value. A component is projected with `t.0`, `t.1` and so on, numbered
from zero.

Records are written `{x: e1, y: e2}`. A record type is closed: it lists
exactly its fields, and two record types are equal only when they
have the same field names with equal field types. A field is read with
`r.x`.

Patterns mirror construction: `(p1, p2)` matches a tuple and
`{x: p1, y: p2}` matches a record. A record pattern may name a subset
of the fields of the scrutinee's record type.

Field access and record patterns are not inferred from the field
name. The type checker first infers the type of the record expression
(or takes the scrutinee type, for a pattern). If that type is a record
type, the field is looked up in it; an absent field is the error
`FieldNotFound`. If the type is anything else, including a type
variable that is not yet resolved, the result is the error
`RecordExpected`. Type annotations have no record form, so `p.x` and
a record pattern on a bare lambda parameter `p` are both
`RecordExpected`, even when the lambda is applied directly to a
record. Field access and record patterns work on expressions whose
record type is already known, such as a `let`-bound record literal,
the result of a function that returns a record, or a parameter passed
through a function whose type is a known record type, as in
`(asPoint p).x` with `let asPoint = fun p -> if true then p else
origin` (`examples/records.par`).

### 5.5 Classes and instances

```
class [C1 a =>] C a where { m1 : τ1; ...; mk : τk };
instance [D1 b, ... =>] C (T b ..) where { m1 = e1; ...; mk = ek };
```

A class has exactly one parameter. Each method has a declared type
that mentions the parameter. A context before the class name names a
superclass: every instance of the class must also be an instance of
the superclass, and the superclass methods are usable wherever the
class is assumed.

The parameter may stand for a type of kind `*` (as in `Eq a`) or for a
type constructor of kind `* -> *` (as in `Functor f`, whose method
has type `(a -> b) -> f a -> f b`). These constructor classes allow
`Functor`, `Applicative` and `Monad` in the prelude.

An instance head is a type constructor applied to distinct type
variables, or a base type such as `Int`. The instance context lists
the constraints the instance needs on those variables. An instance
must define the class methods.

A method's type scheme is `∀a. C a => τ`. Using a method or any
function whose inferred scheme carries a constraint adds the
constraint at the use site; constraints are resolved against the
instances in scope. Classes are implemented by dictionary passing: an
instance becomes a record of method implementations, and a
constrained function takes the dictionary as a hidden argument.

The following program is `crates/parlang/examples/ord.par`:

```parlang
data Box a = MkBox a;
class Eq a => Leq a where { lte : a -> a -> Bool };
class Leq a => Top a where { top : a -> Int };
instance Leq Int where { lte = fun x -> fun y -> x <= y };
instance Eq a => Eq (Box a) where {
  eq = fun x -> fun y -> (match x with
    | MkBox p -> (match y with | MkBox q -> eq p q)) };
instance Leq a => Leq (Box a) where {
  lte = fun x -> fun y -> (match x with
    | MkBox p -> (match y with
      | MkBox q -> if eq p q then true else lte p q)) };
instance Top Int where { top = fun x -> x * 2 };
instance Top a => Top (Box a) where {
  top = fun b -> (match b with
    | MkBox v -> if eq v v then top v + 1 else 0) };
let unBox = fun b -> (match b with | MkBox v -> v);
let maxOf = fun x -> fun y -> if lte x y then y else x;
let le = fun x -> fun y -> if x == y then true else lte x y;
maxOf 3 7 + unBox (maxOf (MkBox 9) (MkBox 4)) * 10
  + top (MkBox 5) * 100
  + (if le (MkBox 1) (MkBox 3) then 10000 else 0)
  + (if le (MkBox 3) (MkBox 1) then 100000 else 0)
```

It prints `11197`. (The original file keeps each declaration on one
line; it is wrapped here for width.)

### 5.6 Built-in classes Eq, Ord and Show

Three classes are built in:

```
class Eq a where { eq : a -> a -> Bool };
class Eq a => Ord a where { compare : a -> a -> Ordering };
class Show a where { show : a -> List Char };
```

| Class | Built-in instances |
|-------|--------------------|
| `Eq` | `Int`, `Bool`, `Char`, `Float`, `Ordering`, `()` |
| `Ord` | `Int`, `Char`, `Float`, `Ordering`, `()` |
| `Show` | `Int`, `Float`, `Char`, `Bool`, `Ordering`, `()`, lists |

`Bool` has no `Ord` instance. The operators `==` and `!=` use `Eq`;
`<`, `<=`, `>` and `>=` use `Ord`.

Tuples of arity two or more and non-empty records have structural
instances: they are in `Eq`, `Ord` or `Show` when every component is.
Tuples compare left to right; records compare field by field in
field-name order. The empty record `{}` and function types have no
instances.

`show` produces these texts:

| Value | Text |
|-------|------|
| `-5`, `2.5` | `-5`, `2.5` |
| `'a'`, `'\n'` | `'a'`, `'\n'` |
| `"hi"` | `"hi"` |
| a list of `1` and `2` | `[1, 2]` |
| `(1, true)` | `(1, true)` |
| `{x: 1, y: false}` | `{x: 1, y: false}` |
| `()`, `LT` | `()`, `LT` |

A list of `Char` shows as a quoted string; any other list shows in
brackets.

User programs may declare further instances of the built-in classes,
for example `instance Show Shape where { show = ... }`. A program
cannot declare a class named `Show` or a class method named `show`
(errors `DuplicateClass` and `DuplicateMethod`). A value binding
such as `let show = ...;` shadows the built-in `show`.

### 5.7 Deriving

```
data T a1 .. an = ... deriving (C1, ..., Ck);
```

Only `Eq`, `Ord` and `Show` can be derived, and only on top-level data
declarations. Each derived instance carries one constraint per type
parameter: `data Tree a = ... deriving (Eq)` produces
`instance Eq a => Eq (Tree a)`. Deriving `Ord` requires `Eq` for the
same type (derived or declared).

Derived `Eq` holds when both values use the same constructor and all
fields are equal. Derived `Ord` orders constructors by their position
in the declaration, then compares fields left to right. Derived `Show`
writes the constructor name followed by its fields, separated by
spaces, in Haskell style. A field text is put in parentheses when it
starts with `-`, or when it starts with an uppercase letter and
contains a space. Thus `So (-1)` and `So (So 1)`, but `So 1`.

A clause that cannot be honoured is a type error of the form
`cannot derive {class} for {ty}: {reason}`, for example when a class
other than `Eq`, `Ord` or `Show` is named or a field type lacks the
needed instance.

The following program is `crates/parlang/examples/deriving.par`:

```parlang
-- Deriving Eq, Ord and Show for user data types.
data Shape = Circle Int | Rect Int Int | Empty deriving (Eq, Ord, Show);
data Tree a = Leaf | Node (Tree a) a (Tree a) deriving (Eq, Ord, Show);
let t = Node Leaf 2 (Node Leaf 3 Leaf);
(if Circle 1 == Circle 1 then 1 else 0)
  + (if Rect 1 2 < Rect 1 3 then 10 else 0)
  + (if Empty > Circle 9 then 100 else 0)
  + (if t == t then 1000 else 0)
  + length (show (Rect 1 (0 - 2))) * 10000
```

It prints `111111`: `show (Rect 1 (0 - 2))` is `Rect 1 (-2)`, eleven
characters long.

## 6. Modules and the Prelude

Every source file is a module. A module may start with an export
header, then import declarations, then its own declarations and an
optional body. The body of an imported module is ignored.

### 6.1 Modules and import declarations

```
import "path";
import "path" (items);
import "path" hiding (items);
import "path" as M;
import "path" as M (items);
import qualified "path" as M;
```

Imports come after the optional header and before all other
declarations. A plain import brings all exported names of the module
into unqualified scope. A selective import brings only the listed
items. A `hiding` import brings everything except the listed items.
Items written `T(A)` or `C(m)` in a hiding list hide only the listed
constructors or methods, not the type or class itself. `as M` adds the
qualified names `M.x` in addition to the unqualified ones. A
`qualified` import adds only the qualified names.

### 6.2 Export headers

```
module (f, (<+>), T, T(..), T(A, B), C, C(m), module M);
```

A module with no header exports all of its own top-level
declarations: values, data types with all constructors, type aliases
and classes with their methods. With a header it exports exactly the
listed items. An item names an own entity or something imported
unqualified; `module M` re-exports everything imported under alias
`M`. Imported names are re-exported only when named this way.
Instances are not listed: every instance of every loaded module is
always visible. An exported operator takes its fixity with it.

### 6.3 Qualified names

`M.x` refers to `x` from the import with alias `M`. It is written with
no space; `M .x` is field access on a value `M`. Constructors and types
may also be qualified (`M.Some`). Built-in operators cannot be
qualified. An unknown alias is the error `UnknownQualifier`.

### 6.4 Path resolution

An import path is resolved by trying, in order:

1. the importer's directory (for the root file, its own directory; in
   the REPL, the current directory);
2. each entry of `PARLANG_PATH`, split like `PATH`;
3. the embedded standard library, which holds `prelude.par` and
   `map.par` (see `docs/MAP_LIBRARY.md`).

Files are identified by canonical path, so each file is loaded once,
even when reached through several imports. An import cycle is an
error, reported as `import cycle: a -> b -> a`. Modules are parsed with
the fixities their imports provide.

### 6.5 Name resolution and shadowing

A value name is looked up in this order:

1. local binders (`fun`, `let`, `match` patterns);
2. own top-level values defined earlier in the module;
3. unqualified imports;
4. the prelude fallback (see §6.6);
5. built-ins.

Types, constructors and classes are looked up in the whole module
first, so their order of declaration does not matter, then in imports,
the fallback and built-ins. If one tier holds two different entities
of the same name, the name is `AmbiguousName`; the same entity reached
by two paths is not ambiguous. A name with no origin is `NotInScope`.

The following program is `crates/parlang/examples/use_stdlib.par`:

```parlang
import "stdlib.par";
let result = compose double triple 5
in result
```

It prints `30`. The following program is
`crates/parlang/examples/qualified.par`:

```parlang
-- Qualified references: S.name is name from the import aliased S.
-- A qualified import adds nothing to the unqualified scope.
import qualified "stdlib.par" as S;
import "stdlib.par" as T (compose);
let answer = T.compose S.double S.triple 7;
S.max answer (compose S.abs S.triple (0 - 1))
```

It prints `42`.

### 6.6 The implicit prelude

Every module outside the standard library implicitly imports
`prelude.par`. Its names fill only the fallback tier, so a module's
own definitions and explicit imports always take precedence over
them. The prelude provides:

```
data List a = Nil | Cons a (List a) deriving (Eq, Ord);
data Option a = None | Some a deriving (Eq, Ord, Show);
class Functor f where { map : (a -> b) -> f a -> f b };
class Functor f => Applicative f where
  { pure : a -> f a; ap : f (a -> b) -> f a -> f b };
class Applicative m => Monad m where
  { bind : m a -> (a -> m b) -> m b };
infixl 1 >>=;
infixl 4 <$>, <*>;
(>>=)      : Monad m => m a -> (a -> m b) -> m b
(<$>)      : Functor f => (a -> b) -> f a -> f b
(<*>)      : Applicative f => f (a -> b) -> f a -> f b
append     : List a -> List a -> List a
foldr      : (a -> b -> b) -> b -> List a -> b
foldl      : (b -> a -> b) -> b -> List a -> b
length     : List a -> Int
reverse    : List a -> List a
filter     : (a -> Bool) -> List a -> List a
concat     : List (List a) -> List a
head       : List a -> Option a
tail       : List a -> Option (List a)
fromOption : a -> Option a -> a
```

`Functor`, `Applicative` and `Monad` have instances for `Option` and
`List`; `Show` for `List` is built in. String literals denote
`List Char` built with `Cons` and `Nil` by plain name.

An explicit import of `"prelude.par"` replaces the implicit one,
together with its selection, hiding or alias. For example,
`import "prelude.par" hiding (length);` frees the name `length` while
keeping the rest. A local `prelude.par` (in the importer's directory
or on `PARLANG_PATH`) wins over the embedded one for an explicit
import. In file mode, unused prelude declarations are dropped before
evaluation. See `docs/PRELUDE.md`.

### 6.7 Modules in the REPL

The REPL keeps a session. Each module is loaded once per session and
its text is cached; paths are resolved again on each input. The latest
import or definition of a name wins. Values may be redefined, but an
input may not define a type, constructor or class that an import
already provides (`ImportedRedefinition`). Because the prelude is a
fallback rather than an import, its types, constructors and classes
may be redefined. Module errors print as `Module error: <message>` in
the REPL and as `module error: <message>` in file mode.

## 7. Evaluation

A program runs only after it has parsed and passed type checking
(§4). This chapter gives the dynamic semantics of the surface
evaluator. Because the program is already well typed, most runtime
checks in the evaluator cannot fail. They remain only as safeguards.

### 7.1 Values

A value is one of the following:

- an integer (`Int`, a signed 64-bit number);
- a floating-point number (`Float`, IEEE 754 double precision);
- a boolean (`Bool`);
- a character (`Char`);
- a tuple of values (the unit value `()` is the empty tuple);
- a record, which maps field names to values;
- a variant, which is a constructor name applied to its payload
  values. `None`, `Some 42` and every list cell built with
  `Cons`/`Nil` are variants, and a string is a list of characters;
- a closure, which holds a parameter, a body expression and the
  environment that was current where the function was written;
- a recursive closure, which is a closure that also holds the name it
  is bound to inside its own body (see §7.5).

Functions are values, so they can be passed, returned and stored in
data structures. They cannot be printed (see §10).

### 7.2 Environments and closures

An environment Γ maps variable names to values. Scoping is lexical.
Evaluating `fun x -> e` captures the current environment in a
closure. Applying the closure evaluates `e` in that captured
environment extended with `x`, not in the environment of the caller.
Extending an environment with a name that is already bound shadows
the earlier binding (§9.1).

### 7.3 Evaluation rules

The judgment `Γ ⊢ e ⇓ v` means that, in environment Γ, the
expression `e` evaluates to the value `v`. Evaluation is strict
(call-by-value). Each premise is evaluated in the order it is
written.

```
Γ ⊢ n ⇓ n        (Int, Float, Bool and Char literals)

Γ(x) = v
---------
Γ ⊢ x ⇓ v

Γ ⊢ fun x -> e ⇓ <x, e, Γ>

Γ ⊢ e1 ⇓ <x, e, Γ'>   Γ ⊢ e2 ⇓ v2   Γ', x = v2 ⊢ e ⇓ v
-------------------------------------------------------
Γ ⊢ e1 e2 ⇓ v

Γ ⊢ e1 ⇓ v1   Γ, x = v1 ⊢ e2 ⇓ v
--------------------------------
Γ ⊢ let x = e1 in e2 ⇓ v

Γ ⊢ c ⇓ true   Γ ⊢ e1 ⇓ v        Γ ⊢ c ⇓ false   Γ ⊢ e2 ⇓ v
---------------------------      ----------------------------
Γ ⊢ if c then e1 else e2 ⇓ v     Γ ⊢ if c then e1 else e2 ⇓ v

Γ ⊢ e1 ⇓ v1   Γ ⊢ e2 ⇓ v2   v = v1 op v2 (defined)
--------------------------------------------------
Γ ⊢ e1 op e2 ⇓ v

Γ ⊢ e1 ⇓ v1  ...  Γ ⊢ en ⇓ vn
-----------------------------------
Γ ⊢ (e1, ..., en) ⇓ (v1, ..., vn)

Γ ⊢ e ⇓ (v0, ..., vn)          Γ ⊢ e ⇓ { ..., l: v, ... }
---------------------          --------------------------
Γ ⊢ e.i ⇓ vi                   Γ ⊢ e.l ⇓ v

Γ ⊢ e1 ⇓ v1  ...  Γ ⊢ en ⇓ vn
-----------------------------
Γ ⊢ K e1 ... en ⇓ K(v1, ..., vn)
```

In an application with several arguments, `f a1 ... an`, the
evaluator first evaluates the function `f`, then the arguments from
left to right, and then applies the function to them one at a time.
Record fields are evaluated in the order they are written. Tuple
indices start at 0.

Arithmetic (`+ - * /`) is defined on two `Int` operands or on two
`Float` operands. Integer arithmetic is checked. If an addition,
subtraction, multiplication or division overflows, evaluation stops
with an error. Dividing by zero is an error for both `Int` and
`Float`. Integer division truncates toward zero. Comparisons on base
values give a `Bool`. Float equality compares the bit patterns
exactly, without a tolerance. For all other types, `==` and the
ordering operators go through the `Eq` and `Ord` classes (§7.7).

### 7.4 Pattern matching

```
Γ ⊢ e ⇓ v   pi is the first pattern that matches v
match(pi, v) = Δ   Γ, Δ ⊢ ei ⇓ w
------------------------------------------------
Γ ⊢ match e with | p1 -> e1 ... | pn -> en ⇓ w
```

The scrutinee is evaluated once. The arms are tried from top to
bottom, and the first matching arm is chosen. A pattern matches as
follows:

- `_` matches any value and binds nothing.
- A variable matches any value and binds it.
- A literal (`Int`, `Bool` or `Char`) matches an equal value.
- A tuple pattern matches a tuple of the same length when each
  element matches.
- A record pattern matches when every field it names is present and
  matches. Fields it does not name are ignored.
- A constructor pattern matches a variant with the same constructor
  name when each payload value matches.

The type checker rejects a match that is not exhaustive (§4). The
runtime error for a value that no arm matches therefore cannot occur
in a well-typed program. It remains only as a backstop.

### 7.5 Recursion and tail calls

`rec f -> fun x -> e` evaluates to a recursive closure. Inside `e`,
the name `f` refers to the closure itself. Applying the closure binds
`f` and the parameters and then evaluates the body.

When the body of a recursive closure calls the closure itself in tail
position, the evaluator reuses the current frame instead of nesting a
new one. Tail position starts at the body and carries through:

- the branches of `if`;
- the body of a `let`, unless the `let` rebinds the recursive name;
- the arm bodies of `match`, unless the pattern rebinds the recursive
  name.

A self-call in one of these positions, with all of the closure's
parameters supplied, runs in constant evaluator depth. Calls that are
not in tail position nest. The evaluator limits this nesting depth
(4,000 levels by default). Exceeding the limit stops evaluation with
the error `recursion limit exceeded`. It does not crash the host
process.

### 7.6 Do-notation

A `do` block is syntactic sugar. The parser rewrites it from the last
statement to the first:

```
do { x <- e; rest }      ==>  bind e (fun x -> do { rest })
do { e; rest }           ==>  bind e (fun _ -> do { rest })
do { let y = e; rest }   ==>  let y = e in do { rest }
do { e }                 ==>  e
```

A block must not be empty, and its last statement must be an
expression. The variable that a bare statement binds cannot be
written in source code, so it can never capture a user name.
The name `bind` is resolved at the place where the block appears, as
an ordinary variable. By default this is the `Monad` method from the
prelude (§6). A program that defines or imports its own `bind` uses
that one in later blocks. The prelude's `bind` works for any type
that has a `Monad` instance:

```parlang
let safeDiv = fun a -> fun b -> if b == 0 then None else Some (a / b);
let calc = fun n -> do { q <- safeDiv 100 n; let r = q + 1; pure (r * 2) };
fromOption 0 (calc 5)
```

This prints `42`.

### 7.7 Class methods at run time

Classes and instances (§5) are not evaluated directly. After type
checking, each instance becomes a dictionary value, which is a record
of its method implementations. Each constrained function receives the
dictionaries it needs as extra arguments, and each use of a method
selects the method from the dictionary that type checking resolved
for that use. A program evaluated without this translation fails if
a `class` or `instance` declaration reaches the evaluator. The
surface evaluator and the Core path use the same translation, so they
make the same method choices (see `docs/adr/0014`).

### 7.8 Evaluation on Core

The `--core` flag runs a program through a second back end. The
typed program is elaborated into an explicitly typed Core IR, the
Core term is linted (type checked again), and it is then run on a
CEK abstract machine. For every program that the surface evaluator
accepts, Core produces the same printed output (§10). The Core
chapters of this specification describe the IR and the machine.

## 8. Operators and Fixity

### 8.1 Built-in operators

The ten built-in operators are reserved. They cannot be redefined and
cannot be given a fixity.

| Operator | Type | Notes |
|----------|------|-------|
| `+ - * /` | `a -> a -> a` | `a` is `Int` or `Float` |
| `== !=` | `a -> a -> Bool` | requires `Eq a` |
| `< <= > >=` | `a -> a -> Bool` | requires `Ord a` |

Both operands of an operator must have the same type, and no numeric
conversion takes place. Integer arithmetic is checked (§7.3). As an
operator value, `(+)` (and likewise `(-)`, `(*)` and `(/)`) has type
`Int -> Int -> Int`. A plain lambda `fun a -> fun b -> a + b` also defaults to `Int`,
even under a `Float` annotation. For `Float`, use a section such as
`(+ 1.5)`.

### 8.2 Precedence and associativity

From tightest to loosest binding:

| Level | Operators | Associativity |
|-------|-----------|---------------|
| highest | application, `.` projection | left |
| 9 | undeclared user operators | left |
| 7 | `*` `/` | left |
| 6 | `+` `-` | left |
| 4 | `==` `!=` `<` `<=` `>` `>=` | none |

An infix chain is resolved by the Haskell 2010 rule. A chain is a
parse error when it mixes two operators of the same precedence that
do not share the same associativity, or when it chains a
non-associative operator, as in `a < b < c`.

### 8.3 User-defined operators

An operator is a maximal run of the characters
`! # $ % & * + / < = > ? @ \ ^ | ~ :` and `-`. A `-` joins an
operator only when a digit or another `-` does not follow it, so
`--` always starts a comment. `.` is never an operator character.
The spellings `=`, `->`, `<-`, `=>`, `|`, `:`, `\`, `@`, `~` and
every spelling that starts with `:` are reserved.

- `let (op) = e;` defines an operator. Class method signatures and
  instance methods also accept `(op)` names.
- `(op)` is the operator used as a value. This form also works for the
  built-in operators, and `(==)` keeps its `Eq` constraint.
- `` a `f` b `` applies the identifier `f` as an infix operator.
- `a op b` means `(op) a b`. An undefined operator or name is
  rejected before type checking: in file mode the module linker
  reports `module error: <m> uses <x>, which is not in scope`; in the
  REPL it is the type error `Unbound variable: <x>`.

### 8.4 Fixity declarations

```
fixity ::= ("infixl" | "infixr" | "infix") DIGIT op { "," op } ";"
op     ::= operator | "`" ident "`"
```

A fixity declaration is a top-level item. It applies to the whole
file, including uses that appear before it. Each operator may be
declared at most once per file. The built-in operators cannot be
redeclared. In the REPL, fixities persist across inputs, and a later
declaration of the same operator replaces the earlier one. When a
module imports an operator into unqualified scope, the operator's
fixity comes with it. A module's own definition of an operator
shadows an imported operator of the same name, together with its
fixity. Example (from `examples/operators.par`):

```parlang
infixl 1 |>;
infixl 6 `minus`;
let (|>) = fun x -> fun f -> f x;
let minus = fun a -> fun b -> a - b;
let piped = 3 |> (+ 1) |> (* 10);
let backtick = 10 `minus` 2 * 3;
piped + backtick
```

This prints `44`. Because `*` binds more tightly than `minus`,
`backtick` evaluates to `4`, and `piped` evaluates to `40`.

### 8.5 Sections

A section is a partially applied operator written in parentheses:

```
(op e)   ==>  fun y -> y op e
(e op)   ==>  fun y -> e op y
```

The variable `y` cannot be written in source code. Sections work
for built-in, user and backtick operators, as in `(+ 1)`, `(10 -)`
and `` (`minus` 2) ``. The section operator must bind more loosely
than every operator inside `e`. `(a * b +)` is valid, but
`(a + b *)` is an error. A section cannot be a tuple element.
`(- e)` is prefix negation, never a section, `(-1)` is the literal
minus one, and `(-)` is the subtraction function.

## 9. Scoping and Evaluation Order

### 9.1 Lexical scope and shadowing

Every binder (`let`, `fun`, `rec` and pattern variables) is visible
only inside its own scope. An inner binding of a name shadows an
outer one for the extent of the inner scope. The outer binding is
unchanged and becomes visible again after that scope ends.

### 9.2 Top-level declaration scope

The top-level declarations of a file are processed in order. A
top-level value is visible to the declarations that follow it and to
the body expression. A reference that appears before a name is
defined does not see that definition. It resolves to an imported
name, then to the prelude, and then to a built-in name, or else it
is rejected as not in scope (§8.3). A recursive function must use
`rec` to
refer to itself (§7.5).

### 9.3 Evaluation order

Evaluation is strict. The following orders are fixed:

- An application evaluates the function first and then the arguments
  from left to right.
- A built-in operator evaluates its left operand before its right
  operand. Neither operator short-circuits.
- `let x = e1 in e2` evaluates `e1` completely before `e2`.
- `if` evaluates the condition and then only the chosen branch.
- `match` evaluates the scrutinee once and then only one arm.
- Tuple elements and record fields are evaluated in the order they
  are written.
- Top-level declarations are evaluated in the order they are written,
  before the body.

Because the language has no side effects other than errors and
non-termination, these rules only decide which error occurs first,
or whether evaluation terminates at all.

### 9.4 Non-termination

A program may fail to terminate. Unbounded recursion outside tail
position stops with `recursion limit exceeded` (§7.5). Unbounded
recursion in tail position runs in constant evaluator depth and so
never stops. For example, `(rec loop -> fun x -> loop x) 0` is well
typed, but evaluating it loops forever.

## 10. Program Output

### 10.1 What is printed

When a program has a body expression, the interpreter prints the
`show` text of the body's value, followed by a newline. The surface
evaluator and the Core machine (`--core`) print the same bytes.

Values of type `Int`, `Bool`, `Char`, `Float`, `()` and `Ordering` are
printed natively. Tuples and non-empty records whose components can be
printed natively are printed natively too. Record fields are printed in
sorted order. For every other type the interpreter prints the result of
`show body`. That result is a string, so it is printed with its quotes.

| Body | Printed |
|------|---------|
| `1 == 2` | `false` |
| `(-1, 2.0, '\n', ())` | `(-1, 2.0, '\n', ())` |
| `{b: true, a: 1}` | `{a: 1, b: true}` |
| `"hi"` | `"hi"` |
| `show 42` | `"42"` |

### 10.2 Defaulting for output

The result type may still contain type variables that are constrained
only by `Show`, `Eq` or `Ord`. These variables default to `()`, so the
result can still be printed. For example, the body `Nil` prints `[]`,
and `(Nil, None)` prints `([], None)`.

### 10.3 Results that cannot be printed

The interpreter checks that the result can be printed before it
evaluates anything. The check fails with a type error in these cases:

- The result is a function, or a type without a `Show` instance. The
  error is `no instance for Show ...`.
- The program defines no string type, i.e. no one-parameter data type
  with the `Cons` and `Nil` constructors. The error text starts with
  `show needs a string type: ...`. This error can only occur when the
  implicit prelude is not in scope (see §6).

### 10.4 REPL output

The REPL reads one input at a time. If the input ends in a body
expression, the REPL prints the line `Type: <type>` and then the
printed value from §10.1. If the input contains only declarations, the
REPL keeps them for later inputs and prints `Declarations added.`.

### 10.5 Trace output

`parlang trace <file>` runs the program on the Core CEK machine and
prints its reduction steps, followed by the line `result: <show text>`.
Linked names are demangled in the steps but never in the `result:` line.
`--fuel N` limits the number of machine steps (default 10000). When the
limit is reached, the error is `trace error: step limit of N exceeded`.
With `--raw`, every raw machine step is printed instead of the reduction
view.

## 11. Errors

### 11.1 Error phases and printed prefixes

In file mode, an error is printed as a single line on standard error,
and the process exits with status 1. Each phase uses its own prefix:

| Phase | File mode prefix | REPL prefix |
|-------|------------------|-------------|
| Parsing | `Parse error:` | `Parse error:` |
| Module loading, linking | `module error:` | `Module error:` |
| Type checking | `type error:` | `Type error:` |
| Surface evaluation | `Error:` | `Evaluation error:` |
| `--core` evaluation | `eval error:` | `eval error:` |

If the root file has an explicit `import`, a parse error in any
module is printed as `module error: in module <m>: ...`. With `--core`, internal
phase failures can also appear: `dictionary insertion error:`,
`elaboration error:` and `lint error:`. If a program type checks, these
indicate an interpreter bug.

Two parse errors protect the interpreter's stack. nesting depth limit of
1000 exceeded: more than 1000 levels open at once, where parentheses
and keyword expressions (let, if, fun, match, do) count together with
nested patterns, parenthesised types, type arrows (one level per arrow)
and nested block comments. expression depth limit of 10000 exceeded: an
expression tree
deeper than 10000 levels, such as a string literal of 10000 characters
or an operator chain of 10000 operands.

### 11.2 Type errors

The following table lists common type error messages. Placeholders are
shown in angle brackets.

| Error | Example message |
|-------|-----------------|
| Unbound variable | `Unbound variable: <x>` |
| Unification | `Cannot unify types: <t1> and <t2>` |
| Occurs check | `Occurs check failed: t<n> occurs in <t>` |
| Missing instance | `no instance for <C> <T>` |
| Ambiguity | `ambiguous type variable in constraint <c>` |
| Duplicate class | `Duplicate class: <C>` |
| Duplicate instance | `Duplicate instance: <i>` |
| Missing method | `Instance <i> does not define method '<m>'` |
| Unknown class | `Unknown class: <C>` |
| Incomplete match | `Non-exhaustive match: missing <p>, ...` |
| Tuple index | `Tuple index <i> out of bounds for tuple of arity <n>` |
| Not a tuple | `Expected tuple type, got <t>` |
| Missing field | `Field '<f>' not found. Available fields: [...]` |
| Not a record | `Expected record type, got <t>` |
| Unknown constructor | `Unknown constructor: <K>` |
| Constructor arity | `Constructor '<K>' expects <n> arguments, but got <m>` |
| Duplicate type | `Duplicate type name: <T>` |
| Duplicate constructor | `Duplicate constructor: <K>` |
| Alias cycle | `Type alias cycle detected: <A> -> <B>` |
| Kind mismatch | `Kind mismatch for <t>: expected kind <k>, found <k'>` |
| Deriving | `cannot derive <C> for <T>: <reason>` |

In file mode an unknown name is reported earlier, by the module
linker (`<m> uses <x>, which is not in scope`, §11.3); the
`Unbound variable` error appears in the REPL.

### 11.3 Module errors

The module loader (see §6) reports these errors after the
`module error:` prefix:

- `module "<p>" imported by <m> was not found (searched: ...)`
- `cannot read module <m>: <reason>`
- `in module <m>: <parse error>`
- `import cycle: <a> -> <b> -> ...`
- `import chain deeper than 256 modules at <m>`
- `conflicting fixities for operator <op> imported into <m>`
- `<m> imports <x> from <n>, which does not export it`
- `module <m> exports <x>, which is not in scope`
- `module <m> exports module <A>, but no import is aliased <A>`
- `module <m> exports <x>, which names entities from more than one module`
- `<m> uses <x>, which is not in scope`
- `<m> uses <x>, which is ambiguous between imports`
- `<m> uses qualifier <A>, but no import is aliased <A>`
- `<m> redefines <x>, which an import provides`

### 11.4 Evaluation errors

Type checking rejects most faulty programs before they run. The
following errors can still occur at run time:

| Error | Message |
|-------|---------|
| Division by zero (Int or Float) | `Division by zero` |
| Integer overflow | `Type error: Integer overflow in addition` |
| Evaluator recursion too deep | `recursion limit exceeded` |
| Opt-in `--fuel N` budget exhausted | `step limit exceeded` |

Subtraction, multiplication and division report
`Integer overflow in subtraction`, `... in multiplication` and
`... in division`. In file mode the line reads
`Error: Type error: Integer overflow in addition`; with `--core` the
messages come from the Core machine, for example
`eval error: division by zero`. Some other evaluation errors also exist, such as an
unbound variable, a missing field, an unknown constructor or a failed
pattern match. These can only occur if an internal invariant is
violated, because the type checker rules them out (see §4 and §7).

## 12. Diagrams

### 12.1 Processing pipeline

```mermaid
flowchart TD
    A["Source file"] --> B["Parse: module header, imports, declarations"]
    B --> C["Load import graph and implicit prelude"]
    C --> D["Link modules"]
    D --> E["Type check: inference, classes, exhaustiveness"]
    E --> F["Dictionary insertion"]
    F --> G["Surface evaluator"]
    F -->|"--core"| H["Elaborate to Core"]
    H --> I["Core lint"]
    I --> J["CEK machine"]
    G --> K["Print show text"]
    J --> K
```

### 12.2 Scopes and closures

A closure captures the environment that exists where it is created.
Bindings that are added later do not affect it (see §9).

```mermaid
graph LR
    E0["env: x = 1"] --> F["fun y -> x + y"]
    F --> C["closure: param y, body, captured env x = 1"]
    E1["later: let x = 5"] -.->|"not seen"| C
    C --> R["applied to 2 gives 3"]
```

### 12.3 Module resolution order

```mermaid
flowchart TD
    I["import path"] --> A{"Found in importer's directory?"}
    A -->|"yes"| U["Use that file"]
    A -->|"no"| B{"Found on PARLANG_PATH?"}
    B -->|"yes"| U
    B -->|"no"| S{"Found in embedded std?"}
    S -->|"yes"| U
    S -->|"no"| X["module error: not found"]
```

## Appendix A: Examples

The test suite executes every file in `crates/parlang/examples`. All of
them are listed in the book's examples appendix. Each program below is
copied from that directory and is followed by the text that the CLI
prints.

### A.1 simple.par

```parlang
let double = fun x -> x + x
in let quadruple = fun x -> double (double x)
in quadruple 5
```

Output: `20`

### A.2 use_stdlib.par

```parlang
import "stdlib.par";
let result = compose double triple 5
in result
```

Output: `30`

### A.3 qualified.par

```parlang
-- Qualified references: S.name is name from the import aliased S.
-- A qualified import adds nothing to the unqualified scope.
import qualified "stdlib.par" as S;
import "stdlib.par" as T (compose);
let answer = T.compose S.double S.triple 7;
S.max answer (compose S.abs S.triple (0 - 1))
```

Output: `42`

## Appendix B: Comparison with Similar Languages

| Feature | ParLang | OCaml | Haskell |
|---------|---------|-------|---------|
| Type inference | Hindley-Milner | Hindley-Milner | HM plus extensions |
| Type classes | Yes, single-parameter | No (modules) | Yes |
| Deriving | Eq, Ord, Show | ppx extensions | Yes, many classes |
| Modules | File imports, exports | Modules, functors | Modules |
| Evaluation | Strict | Strict | Lazy |
| Pattern matching | Yes, exhaustive | Yes, warns | Yes, warns |
| Algebraic types | Yes | Yes | Yes |
| Records | Structural, closed | Nominal | Nominal |
| Mutation | None | Refs, arrays | Via monads |

## Appendix C: Revision History

| Version | Date | Changes |
|---------|------|---------|
| 1.0 | 2024 | Initial specification |
| 2.0 | 2026-12-05 | Rewritten for modules and imports, the implicit prelude, built-in Eq/Ord/Show, deriving, output via show; removed the load expression |

**End of Specification**
