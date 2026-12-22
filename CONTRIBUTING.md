# Contributing to ParLang

Thank you for your interest in contributing to ParLang! This document provides guidelines and best practices for contributing to the project.

## Table of Contents

- [Getting Started](#getting-started)
- [Development Setup](#development-setup)
- [Code Quality Guidelines](#code-quality-guidelines)
- [Testing Guidelines](#testing-guidelines)
- [Documentation Guidelines](#documentation-guidelines)
- [Pull Request Process](#pull-request-process)
- [Code Review Process](#code-review-process)

## Getting Started

### Prerequisites

- Nix with flakes (required): the dev shell from flake.nix pins the Rust
  toolchain (edition 2021) and provides clippy, rustfmt and cargo-llvm-cov
- Run every build command as nix develop . --command <cmd>

### Development Setup

1. **Clone the repository**:
   ```bash
   git clone https://github.com/vansweej/parlang.git
   cd parlang
   ```

2. **Build the project**:
   ```bash
   nix develop . --command cargo build
   ```

3. **Run tests** (always pass --workspace; see the safe wrapper below):
   ```bash
   nix develop . --command cargo test --workspace
   ```

4. **Run the REPL or a file** (type checking runs automatically):
   ```bash
   nix develop . --command cargo run
   nix develop . --command cargo run -- crates/parlang/examples/simple.par
   ```

## Code Quality Guidelines

### General Principles

1. **Clarity over Cleverness**: Write code that is easy to understand and maintain
2. **Minimal Changes**: Make the smallest change necessary to achieve the goal
3. **Test Coverage**: All new features should have tests
4. **Documentation**: Document public APIs and complex algorithms
5. **Error Handling**: Use proper error types, avoid panics in library code

### Rust-Specific Guidelines

#### Avoid Panics in Library Code

**❌ Bad**:
```rust
let number = s.parse::<i64>().unwrap();
```

**✅ Good**:
```rust
let number = s.parse::<i64>()
    .map_err(|_| "integer overflow".to_string())?;
```

**Exception**: Using `unwrap()` or `expect()` is acceptable in:
- Test code (with descriptive messages)
- Internal assertions that are guaranteed by program logic (with comments explaining why)
- Binary/CLI code where a panic is an acceptable failure mode

#### Use Descriptive Error Messages

**❌ Bad**:
```rust
Err(EvalError::TypeError(format!("Type error: {op:?}")))
```

**✅ Good**:
```rust
Err(EvalError::TypeError(format!(
    "Type error in binary operation {:?}: cannot apply to {:?} and {:?}",
    op, left, right
)))
```

#### Checked Arithmetic for User Input

Always use checked arithmetic when dealing with user-provided values:

**❌ Bad**:
```rust
Ok(Value::Int(a + b))  // May overflow silently
```

**✅ Good**:
```rust
a.checked_add(b)
    .map(Value::Int)
    .ok_or_else(|| EvalError::ArithmeticOverflow("addition"))
```

#### Prefer Pattern Matching Over if-let Chains

**❌ Bad**:
```rust
if let Some(x) = opt {
    if let Some(y) = get_y(x) {
        if let Some(z) = get_z(y) {
            // ...
        }
    }
}
```

**✅ Good**:
```rust
match (opt, opt.and_then(get_y)) {
    (Some(x), Some(y)) => {
        // ...
    }
    _ => {
        // ...
    }
}
```

Or use early returns:
```rust
let x = opt?;
let y = get_y(x)?;
let z = get_z(y)?;
```

#### Use Dedicated Error Variants

**❌ Bad**:
```rust
Err(EvalError::TypeError("No pattern matched".to_string()))
```

**✅ Good**:
```rust
Err(EvalError::PatternMatchNonExhaustive)
```

Define specific error variants for different failure modes.

### Parser Combinator Guidelines

#### Document Complex Parsers

Add doc comments explaining:
- What the parser matches
- Examples of valid input
- Any special edge cases

```rust
/// Parse a type annotation for sum type constructors.
/// 
/// Examples:
/// - `Option Int` -> TypeAnnotation with "Option" and args ["Int"]
/// - `Either Bool String` -> TypeAnnotation with "Either" and args ["Bool", "String"]
/// 
/// Type parameters (lowercase) are instantiated with fresh type variables.
/// Concrete types (uppercase) are looked up in the type environment.
fn type_annotation<Input>() -> impl Parser<Input, Output = TypeAnnotation>
```

#### Extract Duplicate Parsers

**❌ Bad**:
```rust
// Integer parsing duplicated in multiple places
many1(digit()).and_then(|s: String| s.parse::<i64>()...)
many1(digit()).and_then(|s: String| s.parse::<i64>()...)
```

**✅ Good**:
```rust
fn integer<Input>() -> impl Parser<Input, Output = i64> {
    many1(digit()).and_then(|s: String| {
        s.parse::<i64>()
            .map_err(|_| StreamErrorFor::<Input>::unexpected_static_message("integer overflow"))
    })
}
```

#### Use Attempt Judiciously

`attempt()` enables backtracking but has performance cost. Use it only when necessary:

```rust
choice((
    attempt(constructor_pattern()),  // Try first, backtrack on failure
    variable_pattern(),              // If first fails, try this
))
```

## Testing Guidelines

### Unit Tests

- Place unit tests in the same file as the code they test (in a `#[cfg(test)] mod tests` block)
- Test both success and failure cases
- Use descriptive test names that explain what is being tested

**Example**:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_integer_parsing_positive() {
        assert_eq!(parse_expr("42"), Ok(Expr::Int(42)));
    }

    #[test]
    fn test_integer_parsing_negative() {
        assert_eq!(parse_expr("-42"), Ok(Expr::Int(-42)));
    }

    #[test]
    fn test_integer_overflow_error() {
        let huge = "99999999999999999999";
        let err = parse_expr(huge).unwrap_err();
        assert!(err.contains("overflow"));
    }
}
```

### Integration Tests

Place integration tests in the `crates/parlang/tests/` directory. These test the system as a whole.
Each file is a separate crate that links the full parser dependency stack, so prefer
extending an existing feature test file rather than adding a new crate when practical.

### Running the Test Suite Safely

Run the suite in a memory-contained user scope so a compile-time memory spike cannot
kill the login session. The project guidance in `AGENTS.md` has the full rationale:

```bash
systemd-run --user --scope -p MemoryAccounting=1 -p MemoryMax=70% -p MemorySwapMax=0 \
  env CARGO_TARGET_DIR=/tmp/parlang-cargo nix develop . --command cargo test --workspace
```

Use the same wrapper for clippy, formatting checks, and coverage commands.
For coverage (bash scripts/coverage.sh), add RUST_MIN_STACK=67108864 to the wrapper's env.

### Test Coverage Goals

Coverage floor: at least 90% line coverage for the workspace and for each crate
(`parlang`, `parlang-core`, `parlang-driver`), measured by `scripts/coverage.sh`
with cargo-llvm-cov, counting `crates/*/src` only, with no source-file exclusions.
See README.md, Code Coverage.

- **Error handling**: Test all error variants
- **Edge cases**: Empty inputs, boundary values, deeply nested structures
- **Regression tests**: Add tests for any bugs fixed

## Documentation Guidelines

### Code Documentation

#### Public APIs

All public functions, types, and modules should have doc comments:

```rust
/// Infers the type of an expression using Algorithm W.
///
/// # Arguments
/// * `expr` - The expression to type check
/// * `env` - The type environment containing variable types
///
/// # Returns
/// A `Result` containing the inferred type and substitution, or a type error.
///
/// # Examples
/// ```
/// let expr = Expr::Int(42);
/// let env = TypeEnvironment::new();
/// let (ty, subst) = infer(&expr, &env)?;
/// assert_eq!(ty, Type::Int);
/// ```
pub fn infer(expr: &Expr, env: &TypeEnvironment) -> Result<(Type, Substitution), TypeError>
```

#### Complex Algorithms

Document the approach and cite sources:

```rust
/// Implements Algorithm W for type inference (Damas & Milner, 1982).
///
/// This is a constraint-based type inference algorithm that:
/// 1. Traverses the expression tree
/// 2. Generates type constraints
/// 3. Solves constraints through unification
/// 4. Returns the principal (most general) type
///
/// Key components:
/// - `unify`: Finds substitutions to make types equal
/// - `generalize`: Creates polymorphic type schemes
/// - `instantiate`: Specializes polymorphic types
```

### User Documentation

User-facing documentation goes in the `docs/` directory:

- **README.md**: Project overview and quick start
- **docs/TYPE_SYSTEM.md**: Type system guide for users
- **docs/TYPE_INFERENCE.md**: Deep dive into type inference
- **docs/ARCHITECTURE.md**: System architecture
- **docs/CLI_AND_REPL.md**, **docs/SYNTAX_TREE.md**, **docs/PARSER_GUIDE.md**: component guides
- **docs/MODULE_*.md**: Module-specific documentation
- **docs/README.md**: Index of all documentation under docs/

#### Documentation Structure

Each documentation file should include:
1. Overview section
2. Table of contents (for long documents)
3. Examples with expected output
4. Common patterns and idioms
5. Known limitations
6. References (where applicable)

## Pull Request Process

### Before Submitting

Prefix each command below with the memory-contained wrapper shown under
"Running the Test Suite Safely", and run them in this order:

1. **Run clippy**: Fix any warnings
   ```bash
   nix develop . --command cargo clippy --workspace --all-targets --all-features -- -D warnings
   ```

2. **Format code**: Use rustfmt
   ```bash
   nix develop . --command cargo fmt
   ```

3. **Run tests**: Ensure all tests pass
   ```bash
   nix develop . --command cargo test --workspace
   ```

4. **Check coverage**: run `bash scripts/coverage.sh` through the contained wrapper with `RUST_MIN_STACK=67108864` and `CARGO_TARGET_DIR=/tmp/parlang-llvmcov` in its `env`; it must exit 0.
   The coverage floor is a merge gate: a change that drops the workspace or any crate below 90% must add tests before merging.

5. **Update documentation**: Add or update docs for any changes

6. **Add tests**: Include tests for new features or bug fixes

### Changelog and Releases

Record every user-visible change as a bullet under `## [Unreleased]` in
[CHANGELOG.md](CHANGELOG.md), using the Keep a Changelog sections (Added,
Changed, Removed, Fixed).

To make a release `X.Y.Z`:

1. Rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD`, add a new empty
   `## [Unreleased]` above it, and update the compare links at the bottom.
2. Bump the version in `Cargo.toml` (`[workspace.package]`) and in
   `crates/parlang/Cargo.toml` (the Nix flake reads the latter), the three
   ParLang entries in `Cargo.lock`, and
   `editors/tree-sitter-parlang/tree-sitter.json`.
3. Update the REPL banners in `README.md` and `docs/CLI_AND_REPL.md`; the
   test `docs_show_current_banners` checks them.
4. After the release branch is merged, tag the merge commit `vX.Y.Z` and push the tag.

### PR Description Template

```markdown
## Description
Brief description of what this PR does.

## Motivation
Why is this change needed? What problem does it solve?

## Changes
- List of specific changes made
- Include before/after behavior if applicable

## Testing
- Describe how you tested the changes
- List any new tests added

## Documentation
- Note any documentation updates
- Link to relevant docs

## Breaking Changes
- List any breaking changes
- Describe migration path if applicable
```

### PR Size Guidelines

- **Small PRs** (< 200 lines): Preferred, easier to review
- **Medium PRs** (200-500 lines): Acceptable if well-organized
- **Large PRs** (> 500 lines): Should be split into smaller PRs when possible

## Code Review Process

### As a Reviewer

1. **Be constructive**: Suggest improvements, don't just point out problems
2. **Ask questions**: If something is unclear, ask for clarification
3. **Check tests**: Verify test coverage and quality
4. **Consider alternatives**: Suggest alternative approaches when appropriate
5. **Be timely**: Try to review within 2-3 days

### As an Author

1. **Respond to feedback**: Address comments or explain why you disagree
2. **Make requested changes**: Or discuss alternatives
3. **Keep discussions focused**: Move complex discussions to issues
4. **Be patient**: Reviews take time
5. **Learn from feedback**: Use it to improve future contributions

## Specific Areas for Contribution

### High Priority

1. **Performance optimization**: Optimize environment cloning and substitution

### Medium Priority

1. **Better error messages**: More context in error messages
2. **Standard library**: Expand the standard library (`crates/parlang/examples/stdlib.par`)
3. **Editor support**: Language server protocol implementation

### Documentation Needs

1. **Tutorial**: Step-by-step tutorial for beginners
2. **Examples**: More complex examples showcasing features
3. **Internals guide**: Deep dive into implementation details
4. **Performance guide**: Tips for writing efficient ParLang code

## Questions?

If you have questions about contributing:
- Open an issue with the "question" label
- Check existing documentation in the `docs/` directory
- Look at recent PRs for examples

## License

By contributing to ParLang, you agree that your contributions will be licensed under the MIT License.
