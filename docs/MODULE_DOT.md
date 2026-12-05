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

From the CLI, every stage, `parsed` included, receives the linked program
(`with_file_program` in `main.rs`): imports and the used parts of the
implicit prelude are linked in, and renamed names are shown demangled. A
file that imports a module or uses the prelude loses its module, import
and fixity declarations in that step, so the CLI never draws an Import
node; Import nodes appear only through the library API.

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

## Node Labels

Expression nodes:

| Node | Label | Edges |
|------|-------|-------|
| Int, Bool, Float | `Int\n{n}`, `Bool\n{b}`, `Float\n{f}` | none |
| Char | `Char\n'{c}'` | none |
| Var | `Var\n{name}` | none |
| BinOp | `BinOp\n{op}` | `left`, `right` |
| If | `If` | `cond`, `then`, `else` |
| Let | `Let\n{x}` or `Let\n{x} : {ty}` | `value`, `body` |
| Fun | `Fun\n{p}` or with `: {ty}` | `body` |
| App | `App` | `func`, `arg` |
| Rec | `Rec\n{name}` | `body` |
| Match | `Match`, children `Arm {i}` | `scrutinee`, `arm {i}` |
| Arm | `Arm {i}` | `pattern`, `result` |
| Tuple | `Tuple` | `elem {i}` |
| TupleProj | `TupleProj\n{i}` | `tuple` |
| TypeAlias | `TypeAlias\n{name}` | `type`, `body` |
| Record | `Record`, children `Field\n{name}` | `field {i}`, `value` |
| FieldAccess | `FieldAccess\n{f}` | `record` |
| TypeDef | `TypeDef\n{name}\n{params}` | `ctor`, `body` |
| Constructor | `Constructor\n{name}` | `arg{i}` (no space) |

Type-expression nodes are `Type\nInt`, `Type\nBool`, `Type\nFun` (edges
`arg` and `ret`) and `TypeAlias\n{name}`.

Pattern nodes:

| Pattern | Label | Edges |
|---------|-------|-------|
| Literal | `Literal\nInt {n}`, `Literal\nBool {b}`, `Literal\nChar '{c}'` | none |
| Variable | `Var\n{name}` | none |
| Wildcard | `Wildcard\n_` | none |
| Tuple | `TuplePattern` | `elem {i}` |
| Record | `RecordPattern`, children `Field\n{name}` | per field |
| Constructor | `ConstructorPattern\n{name}` | `arg {i}` (with a space) |

Declaration nodes:

| Declaration | Label | Edges |
|-------------|-------|-------|
| Let | `Let\n{x}`, optionally with `: {ty}` | `value` |
| Data | `Data\n{name}\n{params}`, children `Constructor\n{c}` | `ctor` |
| TypeAlias | `TypeAlias\n{name}` | `type` |
| Class | `Class\n{name} {param}`, children `Method\n{m} : {ty}` | `method` |
| Instance | `Instance\n{class} {head}`, children `Method\n{m}` | `method`, then `value` |
| Fixity | `Fixity\n{text}` | none |
| Module | `Module\n{text}` | none |
| Import | `Import\n{text}` | none |

## Typed Graphs

`typed_program_to_dot` draws the same shapes as the parsed graph, with
these differences:

- `typed_node_label` adds a line `\n: {type}` to the label of every typed
  expression node. The root is labelled `Program\n: {type}`.
- A typed Let declaration is labelled `Let\n{name}\n: {scheme}`.
- A typed Class has `Method\n{m} : {scheme}` children.
- A typed Instance is labelled `Instance\n{constraint}`. Its method bodies
  hang directly off it through edges labelled `method {m}`, without a
  separate Method node.
- Data, TypeAlias, Field, Constructor, Arm, pattern and Type nodes carry no
  type.
- Like every CLI stage, the typed graph shows the linked program: only
  the prelude declarations the program uses are included.

For `(fun x -> x) 100`, the output contains these substrings:

```text
digraph TypedAST {
node0 [label="Program\n: Int"];
Fun\nx\n: Int -> Int
Int\n100\n: Int
node0 -> node1 [label="body"];
```

The output ends with `}`. For `let id = fun x -> x;` followed by `id 1`,
the declaration label starts with `Let\nid\n: forall t`, and the output
contains the edge `node0 -> node1 [label="decl 0"];`.

## Core Graphs

The `core` and `lint` stages render the elaborated Core term with
`core_to_dot(term: &Term) -> String` from `crates/parlang-core/src/dot.rs`.
That function lives in `parlang-core`, not in this module. The output
starts with `digraph Core {`, has no default lines, and uses the same
`node{n}` ids.

## Limitations

- Data declarations do not draw the `deriving` clause or the argument types
  of their constructors.
- The typed graph has no Fixity, Module or Import nodes.
- `ast_to_dot` and `write_ast_to_dot_file` handle a single expression only,
  and the CLI does not use them.

## Testing

- The unit tests in `crates/parlang/src/dot.rs` include
  `program_to_dot_renders_fixity_decl`,
  `program_to_dot_renders_module_and_import_decls`,
  `typed_dot_identity_header_and_labels`, `typed_dot_let_decl_shows_scheme`,
  `test_program`, `test_escape_label`, `test_match_expr` and
  `test_all_binops`.
- The CLI tests in `crates/parlang/tests/cli_tests.rs` are
  `test_cli_dump_dot`, `test_cli_dump_stage_typed_dot` and
  `test_cli_dump_requires_file`.
- The golden tests in `crates/parlang-driver/tests/golden.rs` cover
  `--dump-dot` for the parsed, typed and lint stages.

```text
cargo test -p parlang --lib dot::tests
cargo test -p parlang --test cli_tests
```

## See Also

- [Syntax Tree Guide](SYNTAX_TREE.md)
- [Parser Guide](PARSER_GUIDE.md)
- [CLI and REPL](CLI_AND_REPL.md)
- [Type Checker Module](MODULE_TYPECHECKER.md)
- [Elaboration](MODULE_ELABORATE.md)
