# ADR 0017: User-Defined Operators, Sections and Fixity

## Status

Accepted (OP-1, OP-2, OP-3, OP-4).

Builds on `docs/adr/0013-type-classes.md` and
`docs/adr/0015-do-notation.md`.

Later changes: fixities now travel with exported operators across
imports (`docs/adr/0018-typed-modules-and-prelude.md`). The implicit
prelude declares the operators >>= (infixl 1) and <$>, <*> (infixl 4).

## Context

The parser had three fixed layers (`cmp_expr`, `add_expr`,
`mul_expr`) for ten built-in operators. Programs could not define
operators, use an operator as a value, write backtick infix or declare
fixities, and the do-notation ADR deferred a `>>=` alias for `bind`.

## Decision

- Lexing: an operator is a maximal run of the characters
  `!#$%&*+/<=>?@\^|~:` plus `-`. A `-` joins an operator only when
  it is not followed by a digit or another `-`, so `x <-1` and
  `a ==-1` keep their meaning and `--` always starts a comment. `.`
  is excluded (projection). Reserved spellings are `=`, `->`, `<-`,
  `=>`, `|`, `:`, `\`, `@`, `~` and every spelling that starts
  with `:` (kept for constructor operators).
- Built-in operators `+ - * / == != < <= > >=` are reserved: they keep
  `Expr::BinOp` nodes and fixed fixities (`*` and `/` infixl 7, `+`
  and `-` infixl 6, comparisons infix 4). They cannot be rebound or
  given a fixity. Eq's method stays `eq`.
- Every other operator, and every identifier between backticks, is a
  user operator: `a op b` is `App(App(Var op, a), b)`. Undeclared user
  operators are infixl 9 (below application, above every built-in).
- An infix chain is parsed flat and resolved by `fixity::resolve_infix`
  (the Haskell 2010 rule): equal precedence without a shared
  associativity, or a non-associative chain, is a parse error.
- `(op)` is the operator as a value. A user operator becomes
  `Var(op)`; a built-in is eta-expanded over the unwritable parameters
  `$lhs` and `$rhs`, so `(==)` keeps the `Eq` constraint.
  `let (op) = e`, class method signatures and instance method bindings
  accept `(op)` names.
- Sections: `(op e)` is `fun $sec -> $sec op e` and `(e op)` is
  `fun $sec -> e op $sec`, also for backtick operators. The section
  operator must end up at the root of the resolved chain (`(a * b +)`
  is valid, `(a + b *)` is an error). `(- e)` is not a section,
  because there is no unary minus; `(-1)` is a literal. A section
  cannot be a tuple element.
- Fixity declarations `infixl N ops;`, `infixr N ops;` and
  `infix N ops;` are top-level items (`Decl::Fixity`; `infix`,
  `infixl` and `infixr` are keywords). N is one digit; the operators
  are user symbolic operators or backtick identifiers; an operator may
  be declared once per program. A declaration applies to the whole file,
  including earlier uses: `parse_program_with_fixities` parses once in
  a lenient mode (fixity errors become placeholders through
  `fixity::tolerate`), collects the declarations, and parses again
  strictly with them unless there are none and nothing was suppressed.
  The installed table is a thread-local (`fixity::with_parse_state`)
  read through `current_fixities()`. Later stages ignore
  `Decl::Fixity`.
- The REPL keeps a fixity table across inputs; it is updated whenever an
  input parses, and a later declaration of the same operator overrides
  an earlier one. A loaded file sees only its own declarations.

## Alternatives rejected

- Rebindable built-in operators: arithmetic and comparison are not
  class-based (only `==` goes through `Eq`), so they would need a
  name-based typing story first.
- Renaming Eq's method to `(==)`: it would break every existing
  instance for no new expressiveness.
- An unresolved operator-chain node in the AST, resolved after parsing:
  every `Expr` consumer would need to handle it.
- A textual pre-scan for fixity declarations: it would duplicate the
  lexer's handling of strings, characters and comments.
- Fixity declarations that only apply after their position: not
  Haskell-like and surprising in larger files.

## Consequences

- `examples/operators.par` declares `>>=` and `|>` as infixl 1,
  `++` as infixr 5 and the backtick operator `minus` as infixl 6,
  defines `>>=` as an alias of `bind`, and uses sections and backtick infix. It
  evaluates to `256644` on the surface evaluator and on Core.
- `||`, `&&`, `|>`, `>>=` and similar spellings are legal user
  operators; an undefined one is an unbound-variable type error.
- `x-1` without spaces is still the application of `x` to `-1`.
- The editor grammars highlight any operator-character run and backtick
  identifiers as operators.
- Deferred: composition with `.`, constructor operators starting with
  `:`, local fixity declarations, exporting fixities from loaded files,
  negation sections.

## References

- `crates/parlang/src/fixity.rs`
- `crates/parlang/src/parser.rs` (`infix_expr`, `operator_symbol`,
  `tuple_or_paren`, `fixity_decl`, `parse_program_with_fixities`)
- `crates/parlang/src/main.rs` (REPL fixity table)
- `crates/parlang/examples/operators.par`
- `docs/adr/0013-type-classes.md`
- `docs/adr/0015-do-notation.md`
