# DOT Module (crates/parlang/src/dot.rs)

The DOT module turns ParLang syntax trees into Graphviz DOT text, so that
you can look at how a program was parsed and type-checked. It only builds
text and never calls Graphviz itself.

## Overview

DOT is the plain-text graph language that Graphviz reads. ParLang can
produce three kinds of graph:

| Graph | Header | Producer |
|-------|--------|----------|
| Parsed AST | `digraph AST {` | `program_to_dot` (crates/parlang/src/dot.rs) |
| Typed AST | `digraph TypedAST {` | `typed_program_to_dot` (crates/parlang/src/dot.rs) |
| Core IR | `digraph Core {` | `core_to_dot` (crates/parlang-core/src/dot.rs) |

## Producing Graphs

Graphs are produced from the command line with `--dump-dot`. This flag
needs a source file, because there is no stdin mode. It belongs to the
same `dump_mode` group as the text dump `--dump`. `--stage` chooses the
pipeline stage and defaults to `parsed`.

| `--stage` | Function used | Header |
|-----------|---------------|--------|
| `parsed` | `program_to_dot` | `digraph AST {` |
| `typed` | `typecheck_program_typed`, then `typed_program_to_dot` | `digraph TypedAST {` |
| `core` | `pipeline::dump_core`, then `core_to_dot` | `digraph Core {` |
| `lint` | `pipeline::dump_lint`, then `core_to_dot` | `digraph Core {` |

If the type check fails at the `typed` stage, the CLI prints
`type error: ...` and no graph. The `parlang-driver` binary takes the
same flags.

```text
parlang crates/parlang/examples/simple.par --dump-dot > ast.dot
parlang crates/parlang/examples/simple.par --dump-dot --stage typed
parlang crates/parlang/examples/simple.par --dump-dot --stage core
dot -Tpng ast.dot -o ast.png
```

The last command needs Graphviz, which is an external tool.

```mermaid
flowchart LR
  src[Source file] --> parse[Parse]
  parse --> link[Link imports and prelude]
  link --> ast[program_to_dot]
  link --> tc[Type check]
  tc --> typed[typed_program_to_dot]
  tc --> elab[Elaborate]
  elab --> core[core_to_dot]
```

## Public API

All functions return the DOT text as a `String`. None of them write to
standard output.

- `program_to_dot(program: &Program) -> String` renders a parsed program
  with the header `digraph AST`.
- `typed_program_to_dot(program: &TypedProgram) -> String` renders a
  type-checked program with the header `digraph TypedAST`. It is marked
  `#[must_use]`.
- `ast_to_dot(expr: &Expr) -> String` renders a single expression with the
  header `digraph AST`.
- `write_ast_to_dot_file(expr: &Expr, path: &str) -> io::Result<()>`
  writes the output of `ast_to_dot` to a file.

`crates/parlang/src/lib.rs` re-exports only `program_to_dot` and
`typed_program_to_dot`. The other two are reachable as `parlang::dot::...`.
No CLI code calls them; they are used only by tests and a doc
example. Everything else is private: `expr_to_dot`, `pattern_to_dot`,
`type_expr_to_dot`, `binop_label`, `escape_label`, the `dot_*` helpers and
the typed helpers.

## Graph Format

- Header: the output starts with `digraph AST {` or `digraph TypedAST {`,
  followed by the defaults `node [shape=box, style=rounded];` and
  `edge [fontsize=10];`, and then a blank line. Core graphs start with
  `digraph Core {` and have no default lines.
- Node ids: `NodeIdGenerator` hands out `node0`, `node1`, ... in
  the order nodes are created. The program root is `node0`. Core graphs use the same
  `node{n}` scheme.
- Root: the root node is labelled `Program`. Each declaration hangs off it
  through an edge labelled `decl {index}`, and the program body through an
  edge labelled `body`.
- Edges: edge labels name the child's role, for example `left`, `cond` or
  `arm 0`.
- Labels: `\n` inside a label is the two-character DOT line break.
  `escape_label` escapes backslashes, double quotes and newlines. Char
  labels get extra escaping.

## See Also

- [Syntax Tree Guide](SYNTAX_TREE.md)
- [Parser Guide](PARSER_GUIDE.md)
- [CLI and REPL](CLI_AND_REPL.md)
- [Type Checker Module](MODULE_TYPECHECKER.md)
- [Elaboration](MODULE_ELABORATE.md)
