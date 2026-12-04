# ParLang Documentation

Welcome to the comprehensive documentation for ParLang, a small ML-alike functional language written in Rust.

## 📚 Table of Contents

### Getting Started
- [Main README](../README.md) - Quick start guide and basic usage
- [Examples Guide](EXAMPLES.md) - Tutorial-style examples from basic to advanced
- [Language Specification](LANGUAGE_SPEC.md) - Formal language specification

### Core Documentation
- [Architecture Guide](ARCHITECTURE.md) - System architecture and design
- [Type System](TYPE_SYSTEM.md) - Hindley-Milner type inference
- [Sum Types](SUM_TYPES.md) - Algebraic data types and pattern matching
- [Exhaustiveness Checking](EXHAUSTIVENESS_CHECKING.md) - Pattern-match checking (partial: sum types and Bool only)
- [Generic Types](GENERIC_TYPES.md) - Parameterized types and type inference
- [Records](RECORDS.md) - Product types with named fields
- [The Implicit Prelude](PRELUDE.md) - List, Option, Functor/Applicative/Monad and list functions available in every program
- [API Reference](API_REFERENCE.md) - API documentation for library users (partial coverage; see the reference for scope)
- [Editor Support](EDITOR_SUPPORT.md) - Neovim (tree-sitter) and bat syntax highlighting

### Module Documentation
- [AST Module](MODULE_AST.md) - Abstract syntax tree data structures
- [Parser Module](MODULE_PARSER.md) - Parser implementation using combinators
- [Evaluator Module](MODULE_EVAL.md) - Expression evaluation and runtime
- [Main Module](MODULE_MAIN.md) - CLI and REPL interface
- [Elaboration Module](MODULE_ELABORATE.md) - Surface-to-Core elaboration from the typed AST
- [Module System](MODULE_MODULES.md) - Import graph loading, interfaces, name resolution and linking

### Architecture Decision Records
- [ADR 0009: Surface to Core Elaboration](adr/0009-surface-to-core-elaboration.md) - Typed AST to explicitly typed Core, tuple and closed-record encodings, hard rejections, differential oracle
- [ADR 0010: Kernel Eligibility Predicate](adr/0010-kernel-eligibility-predicate.md)
- [ADR 0011: Core Kinds](adr/0011-core-kinds.md)
- [ADR 0012: Surface Higher-Kinded Types on Core](adr/0012-surface-higher-kinded-types.md)
- [ADR 0013: Type Classes](adr/0013-type-classes.md) - Haskell 98 single-parameter classes, built-in Eq, executable via dictionary passing (ADR 0014)
- [ADR 0014: Dictionary Passing](adr/0014-dictionary-passing.md) - Dictionary insertion shared by the surface evaluator, both REPLs and Core
- [ADR 0015: Do-Notation](adr/0015-do-notation.md) - Parser desugar of do blocks to bind and let
- [ADR 0016: Superclasses](adr/0016-superclasses.md) - Class contexts, superclass entailment and superclass dictionary fields
- [ADR 0017: User-Defined Operators, Sections and Fixity](adr/0017-operators.md) - Operator lexing, sections, backtick infix and whole-file fixity declarations
- [ADR 0018: Typed Modules and the Implicit Prelude](adr/0018-typed-modules-and-prelude.md) - Imports, exports, collision-only linking, REPL sessions and the fallback prelude
- [ADR 0019: Built-in Ord, Show and Deriving](adr/0019-built-in-ord-show-and-deriving.md) - Ord and Ordering, Show with String = List Char, deriving, structural instances and output via show

## 📖 Documentation Overview

### [Architecture Guide](ARCHITECTURE.md)
**For**: Developers, contributors, architects

Comprehensive overview of ParLang's architecture including:
- System architecture with component diagrams
- Data flow and component interaction
- Module structure and dependencies
- Design decisions and trade-offs
- Performance characteristics
- Extension points

**Mermaid Diagrams**: system architecture, data flow, testing strategy, and more

### [Language Specification](LANGUAGE_SPEC.md)
**For**: Language users, implementers, researchers

Formal specification of the ParLang language including:
- Complete lexical structure and syntax
- Formal grammar in BNF/EBNF notation
- Type system and semantics
- Operational semantics with formal rules
- Operator precedence and associativity
- Scoping rules and evaluation order
- Comparison with other functional languages

**Mermaid Diagrams**: syntax railroad diagrams, type hierarchy, and evaluation flows

### [Examples Guide](EXAMPLES.md)
**For**: New users, learners, developers

Tutorial-style guide with 80+ examples covering:
- Progressive learning path from basics to advanced
- All language features with explanations
- Common patterns and idioms
- Real-world use cases
- Best practices
- Common mistakes to avoid
- Reference to example `.par` files

### [API Reference](API_REFERENCE.md)
**For**: Library users, integrators

API documentation for the AST, parser, and evaluator modules and error handling (the typechecker, types, exhaustiveness, and dot modules, and the parlang-core crate, are not covered), including:
- Public API exports
- Selected types with examples
- Documentation for selected functions
- Usage patterns
- Error handling guide
- Integration examples
- Embedding ParLang in Rust applications

## 🔧 Module Documentation

### [AST Module](MODULE_AST.md)
**Exports**: `Expr`, `BinOp`

Documents the Abstract Syntax Tree data structures:
- Expression types and variants
- Binary operators
- Display trait implementation
- AST construction examples
- Design considerations

**Mermaid Diagrams**: Expression tree visualizations, type hierarchies

### [Parser Module](MODULE_PARSER.md)
**Exports**: `parse_expr()` and `parse_program()` functions

Documents the parser implementation:
- Parser combinator approach
- Atomic and composite parsers
- Operator precedence handling
- Error handling
- Testing strategy

**Mermaid Diagrams**: Parser architecture, parsing pipeline, precedence hierarchy

### [Evaluator Module](MODULE_EVAL.md)
**Exports**: `eval()`, `Value`, `Environment`, `EvalError`

Documents the interpreter/evaluator:
- Runtime values and types
- Environment management
- Evaluation algorithm
- Closure semantics
- Error handling

**Mermaid Diagrams**: Evaluation flows, closure handling, environment structure

### [Main Module](MODULE_MAIN.md)
**Exports**: Binary executable

Documents the CLI/REPL interface:
- REPL mode (interactive)
- File execution mode
- Command-line argument handling
- Error reporting
- User interaction patterns

**Mermaid Diagrams**: CLI flows, REPL loop, error handling

## 🎯 Quick Navigation

### I want to...

**Learn ParLang**
1. Start with [Main README](../README.md) for syntax basics
2. Follow [Examples Guide](EXAMPLES.md) for hands-on learning
3. Reference [Language Specification](LANGUAGE_SPEC.md) for details

**Use ParLang as a library**
1. Check [API Reference](API_REFERENCE.md)
2. See integration examples
3. Review module documentation as needed

**Understand the implementation**
1. Read [Architecture Guide](ARCHITECTURE.md) for overview
2. Dive into individual [Module Documentation](#module-documentation)
3. Study [Language Specification](LANGUAGE_SPEC.md) for semantics

**Contribute to ParLang**
1. Understand [Architecture Guide](ARCHITECTURE.md)
2. Read relevant [Module Documentation](#module-documentation)
3. Review extension points and design decisions
4. See testing strategies

**Implement a similar language**
1. Study [Language Specification](LANGUAGE_SPEC.md)
2. Analyze [Architecture Guide](ARCHITECTURE.md)
3. Review [Parser Module](MODULE_PARSER.md) for parser combinators
4. Study [Evaluator Module](MODULE_EVAL.md) for semantics

## 🔍 Mermaid Diagram Index

The documentation includes Mermaid diagrams visualizing:

**Architecture & System Design** (ARCHITECTURE.md)
- System architecture diagram
- Component interaction sequence diagram
- Data flow diagrams
- Module dependency graph
- Testing strategy diagram

**Language Specification** (LANGUAGE_SPEC.md)
- Syntax railroad diagrams
- Type hierarchy diagrams
- Scoping visualizations
- Evaluation strategy flowcharts
- Operator precedence diagrams

**Module Implementation**
- Parser pipeline and precedence (MODULE_PARSER.md)
- AST structure and trees (MODULE_AST.md)
- Evaluation flows and closures (MODULE_EVAL.md)
- CLI and REPL flows (MODULE_MAIN.md)

## 📝 Contributing to Documentation

When contributing to or extending the documentation:

1. **Maintain consistency** - Follow existing structure and style
2. **Use Mermaid** - Add diagrams for complex concepts
3. **Include examples** - Every concept should have code examples
4. **Cross-reference** - Link to related documentation
5. **Test examples** - Verify all code examples work
6. **Update index** - Keep this README.md in sync

## 🔗 External Resources

- [ParLang Repository](https://github.com/vansweej/parlang)
- [Combine Parser Combinators](https://github.com/Marwes/combine)
- [Rust Documentation](https://doc.rust-lang.org/)

## 📄 License

All documentation is part of the ParLang project and is licensed under the MIT License.

---

**Last Updated**: 2026-02-13  
**Documentation Version**: 1.0  
**ParLang Version**: 0.1.0
