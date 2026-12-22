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

## Expressions and Precedence

Expression parsing is split into layers. Each layer calls the next, tighter
one:

| Layer | Parses |
|-------|--------|
| `expr` | The top-level expression |
| `infix_expr` | Operator chains, resolved by `resolve_infix` |
| `app_expr` | Function application. It also collects constructor arguments. |
| `proj_expr` | Projections: `.0`, `.1` and `.field` |
| `primary` | `data ... in`, `type ... in`, `let`, `if`, `match`, `rec`, `fun`, `do`, then `atom` |
| `atom` | Literals, strings, names, constructors, operator values, parentheses, sections, tuples, records |

Operator precedence, from loosest to tightest:

| Operators | Fixity |
|-----------|--------|
| `== != < <= > >=` | `infix 4` (non-associative) |
| `+ -` | `infixl 6` |
| prefix `-` at an operand start | like binary `-`, `infixl 6` |
| `* /` | `infixl 7` |
| user and backtick operators | default `infixl 9` |
| `.` composition (a `.` immediately followed by whitespace) | fixed `infixr 9` |
| application | tighter than every operator |
| projection | tighter than application |

Comparisons do not chain, so `1 < 2 < 3` is a parse error. `do` blocks are
desugared to `bind` during parsing.

## Operators, Fixity and Sections

A fixity declaration has the form `infixl`, `infixr` or `infix`, then a
single digit, then one or more operators separated by commas. Only user
operators may be given a fixity. Declaring the same operator twice is an
error. A fixity declaration applies to the whole file, including uses that
come before it.

```parlang
infixr 5 ++; infixl 7 `div`, <+>; infix 4 <=>;
```

`crates/parlang/src/fixity.rs` provides the following:

- `Assoc` and `Fixity`. `Fixity::DEFAULT` is `infixl 9`.
- `InfixOp` (`Builtin` or `User`) and `builtin_fixity`.
- `FixityTable`, with the methods `insert`, `lookup`, `entries` and
  `extend_from`.
- `resolve_infix`, which uses Haskell 2010 style precedence climbing.
  Built-in operators become `BinOp` nodes. User operators become curried
  `App` nodes. A clash between associativities reports
  `FixityError::AssociativityConflict`.

Sections are handled by `tuple_or_paren`, `right_section`, `paren_element`,
`resolve_left_section` and `resolve_right_section`:

- `(+ 1)` becomes `fun $sec -> $sec + 1`.
- `(1 +)` becomes `fun $sec -> 1 + $sec`.
- `(+)` is eta-expanded into a two-argument function.
- `(- 1)` is rejected as a section. `(-1)` is the literal `Int(-1)`.
- A section cannot be a tuple element.
- After resolution, the section operator must be at the root of the
  expression: `(a * b +)` is accepted, `(a + b *)` is an error.

`binder_name` accepts either an identifier or a user operator in
parentheses:

```parlang
let (<+>) = fun x -> fun y -> x in 1 <+> 2
```

## Patterns and Type Annotations

Patterns can be literals (Int, including negative values, Bool and Char),
variables, the wildcard `_`, tuples, partial records, and constructors,
which may be qualified. There are no float patterns. Type annotations can
be concrete types, type variables, function types, applied type
constructors and applied type variables. Qualified type, class and pattern
names are covered by the test `qualified_types_classes_and_patterns_parse`.

## Fixity in Two Passes

An operator's fixity can be declared after the operator is used, and
imports can supply more fixities. Because of this, a single parse cannot
know how to group every operator chain. `parse_program_with_fixities`
therefore works in two passes:

1. Pass 1 is lenient and starts from an empty table. It collects the
   file's own fixity declarations (`declared_fixities`, which rejects
   duplicates).
2. The parser merges those declarations over the base table it was given.
3. Pass 2 is strict and uses the merged table. Pass 2 is skipped when the
   merged table is empty and pass 1 suppressed nothing.

The parse state is thread-local. `with_parse_state(table, lenient, f)`
installs the state, returns `(R, suppressed)`, and restores the previous
state with a drop guard. `current_fixities` reads the installed table.
`tolerate(err)` returns the error in strict mode. In lenient mode it
records a suppressed error and returns a placeholder instead.

The module loader in `crates/parlang/src/modules/graph.rs` first calls
`parse_outline` to find a file's imports, then loads those imports. Next it
builds a base table from three sources:

- the unqualified fixities of the imported modules, unless the importer
  shadows them;
- the prelude's fallback fixities;
- qualified keys of the form `Alias.op`.

The loader then calls `parse_program_with_fixities` with this base table
and keeps the resulting table for the root file. The REPL passes its
accumulated fixity table with each input.

```mermaid
flowchart TD
    A["source file"] --> B["parse_outline (lenient)"]
    B --> C["load imports"]
    C --> D["base table: imports, prelude, Alias.op"]
    D --> E["pass 1: lenient, collect fixities"]
    E --> F["merge declared over base"]
    F --> G["pass 2: strict parse"]
    G --> H["Program and FixityTable"]
```

## Errors

Parse errors are plain `String` values. There is no dedicated `ParseError`
type. An error from combine's `easy_parse` is formatted as
`Parse error: <err>`. Input left over after an expression produces
`Parse error: Unexpected input after expression: ...`. The `Parse error: `
prefix is added once, by the parser; combine's own message then begins
`Parse error at <position>`. The CLI, the REPL and `parlang-driver` print
the message unchanged.

Two depth limits protect the stack (constants in depth.rs). The parser
wraps primary (and the pattern, type and block-comment recursion points
described below) in a counter that keeps at most MAX_PARSE_NESTING (1000)
levels open, with parentheses and keyword expressions (let,
if, fun, match, do) counted together. Past it, the parse fails with
Parse error: nesting depth limit of 1000 exceeded; a sticky flag in the
parse state makes the error survive combine backtracking. After a
successful parse, check_program_depth rejects trees deeper than
MAX_AST_DEPTH (10000) with Parse error: expression depth limit of 10000
exceeded, and operator chains of 10000 or more operands get the same
error before fixity resolution. The same nested counter wraps the
recursive points of patterns, type expressions (each parenthesised type
and each -> arrow) and nested block comments, always after the opening
token, so they share the 1000-level budget.

## Implementation Notes

- `attempt()` is used in many places, mostly in
  `atom`, `primary`, patterns, type annotations, data headers, qualified
  names, `word` and the comment parsers. CONTRIBUTING.md asks for sparing
  use because `attempt()` disables combine's fast path.
- `#![recursion_limit = "512"]` in `crates/parlang/src/lib.rs` is required
  by the deeply nested combine parser types. Do not lower it.
- `parser.rs` has exactly one `unreachable!`. It is in `proj_expr`, for a
  projection tag other than 0 or 1.
- Integer literals use checked conversion, so overflow becomes a parse
  error instead of a panic.

## Tests Worth Reading

These tests are in the `tests` module of `crates/parlang/src/parser.rs`:

- `user_operator_is_infixl_9` - the default fixity
- `backtick_identifier_is_an_infix_application` - backtick infix
- `parenthesised_builtin_operator_is_eta_expanded` - `(+)`
- `right_builtin_section`, `left_builtin_section` - sections
- `minus_is_not_a_section` - `(- 1)` versus `(-1)`
- `section_operands_follow_fixity` - the section root rule
- `parses_fixity_declarations` - fixity syntax
- `infixr_declaration_makes_chains_right_nested` - right associativity
- `declared_non_associative_operator_cannot_chain` - `infix` errors
- `comparisons_still_do_not_chain` - `1 < 2 < 3`
- `module_header_parses_every_export_form` - export lists
- `import_forms_parse`, `import_round_trips_through_display` - imports
- `qualified_import_needs_an_alias` - `qualified` without `as`
- `imports_must_precede_declarations` - program ordering
- `parse_outline_reads_imports_before_fixities_are_known` - the outline pass
- `qualified_names_parse_to_dotted_strings` - `M.f`
- `qualified_types_classes_and_patterns_parse` - qualified names in types
- `data_deriving_clause_parses_in_both_forms` - `deriving`
- `test_do_bind_statement_desugars_to_bind` - do-notation
- `dash_dash_after_an_operator_is_a_comment` - `+--`
- `test_nested_block_comment` - `{- {- -} -}`
- `test_string_desugaring_abc` - strings become lists

## Extending the Parser

1. Add the AST node in `ast.rs` and document it in
   [SYNTAX_TREE.md](SYNTAX_TREE.md).
2. Add a new reserved word to `KEYWORDS` only if it must never be an
   identifier. Otherwise match it as a contextual word with `word()`.
3. Put the new combinator in the correct layer (`primary` for a keyword
   form, `atom` for new literals), and keep `attempt()` to a minimum.
4. Return errors as values. Do not use `unwrap` or `panic!`, and use
   `tolerate` for anything that depends on fixities.
5. Add tests to the `tests` module of `parser.rs`. Update the typechecker,
   the elaborator and the evaluator to handle the new node.

## See Also

- [SYNTAX_TREE.md](SYNTAX_TREE.md) - the AST the parser produces
- [CLI_AND_REPL.md](CLI_AND_REPL.md) - how the CLI and REPL call the parser
- [MODULE_MODULES.md](MODULE_MODULES.md) - module loading and imports
- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md) - the language reference
- [adr/0017-operators.md](adr/0017-operators.md) - operator design
- [adr/0015-do-notation.md](adr/0015-do-notation.md) - do-notation
- [adr/0018-typed-modules-and-prelude.md](adr/0018-typed-modules-and-prelude.md) - typed modules and the prelude
