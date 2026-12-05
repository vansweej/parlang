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

**End of Specification**
