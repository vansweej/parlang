# Parser Guide

This chapter belongs to the book part "Inside the interpreter". It shows how
ParLang source text becomes a syntax tree. The parser is written with the
`combine` parser-combinator library. Most of it is in
`crates/parlang/src/parser.rs`. Operator fixities and infix-chain resolution
are in `crates/parlang/src/fixity.rs`. The parser produces the `Program` and
`Expr` types from `crates/parlang/src/ast.rs`, which are described in
[SYNTAX_TREE.md](SYNTAX_TREE.md).

## Entry Points

| Function | Signature (informal) | Use |
|----------|----------------------|-----|
| `parse_program` | `&str -> Result<Program, String>` | Parses a whole file. Calls `parse_program_with_fixities` with an empty fixity table. |
| `parse_program_with_fixities` | `&str, &FixityTable -> Result<(Program, FixityTable), String>` | Parses a file using fixities inherited from imports or the REPL. Returns the merged table. |
| `parse_outline` | `&str -> Result<Program, String>` | Runs one lenient pass. The header, imports and declaration names are exact. Only the grouping of user operators may be wrong. |
| `parse_expr` | `&str -> Result<Expr, String>` | Parses one expression. Input that contains declarations is rejected. |
| `program` | combine parser | The public combinator that the functions above wrap. |
| `KEYWORDS` | `pub const` | The reserved-word list. |

`crates/parlang/src/lib.rs` re-exports `parse_expr`, `parse_program` and
`parse_program_with_fixities`. `parse_outline` is not re-exported. It is used
by `pipeline.rs` and by `modules/graph.rs`.

`parse_expr` reports `Expected a single expression, found declarations`
or `Expected an expression, found none` when its input is not a single
expression.

## Lexical Structure

**Comments.** `--` starts a comment that runs to the end of the line.
`{- ... -}` is a block comment. Block comments nest, and an unterminated
block comment is a parse error. The `spaces()` parser skips both kinds of
comment.

**Identifiers.** An identifier is a letter followed by letters, digits or
`_`, and it must not be a keyword. A constructor name starts with an
uppercase letter. A qualified name such as `M.f` is stored as a dotted
string. `M .f` (with a space) is field access instead.

**Keywords** (`KEYWORDS`):

```
let in if then else fun true false rec match with type data
class instance where do infix infixl infixr import module
```

**Contextual words.** `qualified`, `as`, `hiding` and `deriving` are matched
by `word()` only where the grammar expects them, so they can still be used
as identifiers. `module` also appears inside export lists. See the tests
`contextual_import_words_stay_identifiers` and
`deriving_is_a_contextual_word`.

**Literals.**

| Kind | Form | Notes |
|------|------|-------|
| Int | optional `-`, then digits | Overflow is a parse error. `-10` is the literal `Int(-10)`. |
| Float | digits `.` digits | An optional leading `-` is allowed. |
| Char | `'a'` | Escapes: `\n \t \r \\ \' \"` |
| String | `"abc"` | The same escapes as Char, plus `\0`. Strings desugar to `Cons`/`Nil` at parse time. |
| Import path | `"path"` | A raw string with no escape processing. |

**Operator characters.** An operator is a run of
`! # $ % & * + / < = > ? @ \ ^ | ~ :` and `-`. A `-` joins an operator only
when it is not followed by a digit or by another `-`. `.` is not an
operator character. So `1 +-- note` followed by `2` on the next line parses
as `1 + 2` (test `dash_dash_after_an_operator_is_a_comment`).

**Reserved spellings.** `=`, `->`, `<-`, `=>`, `|`, `:`, `\`, `@`, `~` and
any spelling that starts with `:` cannot be user operators.
`classify_operator` maps the ten built-ins (`+ - * / == != < <= > >=`) to
`BinOp`. Every other operator is a user operator. You can use a function
as an infix operator with backticks: ``a `f` b`` or ``a `M.f` b``.
Qualified user operators such as `M.++` are accepted. Qualified built-ins
such as `M.+` are rejected.

## Program Structure

`program()` reads the following parts, in this order:

1. Leading whitespace and comments.
2. An optional module header, which must come first:

   ```parlang
   module (double, (>>=), Tree(..), Shape, Eq(eq, (<+>)), module L);
   ```

3. Zero or more imports, each ending in `;`. All imports must come before
   any declaration (test `imports_must_precede_declarations`):

   ```parlang
   import "p" hiding (map);
   ```

4. Zero or more declarations in any order, each ending in `;`: `let`,
   `data` (with an optional `deriving` clause), `type`, `class`, `instance`
   and fixity declarations.

   ```parlang
   data T a = A | B a (T a) deriving (Eq, Ord, Show);
   infixr 5 ++;
   ```

5. An optional trailing expression, which is the program body and has no
   `;` after it.

## See Also

- [SYNTAX_TREE.md](SYNTAX_TREE.md) - the AST the parser produces
- [CLI_AND_REPL.md](CLI_AND_REPL.md) - how the CLI and REPL call the parser
- [MODULE_MODULES.md](MODULE_MODULES.md) - module loading and imports
- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md) - the language reference
- [adr/0017-operators.md](adr/0017-operators.md) - operator design
- [adr/0015-do-notation.md](adr/0015-do-notation.md) - do-notation
- [adr/0018-typed-modules-and-prelude.md](adr/0018-typed-modules-and-prelude.md) - typed modules and the prelude
