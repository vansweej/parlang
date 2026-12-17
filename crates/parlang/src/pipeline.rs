//! Shared Core pipeline used by the parlang and parlang-driver binaries: elaborate, lint, run, dump and trace on Core.

use std::collections::BTreeSet;
use std::path::Path;

use crate::dictionary::{erase_program, insert_dictionaries};
use crate::elaborate::{ElabError, ElabSession};
use crate::modules::{link, load_graph, FsSource, Linked};
use crate::parser::parse_outline;
use crate::typechecker::{TypeEnv, TypeError};
use crate::typed_ast::{TypedDecl, TypedProgram};
use crate::{
    check_elaborated, elaborate_program, typecheck_program_typed_with_env, Decl, Elaborated,
    Program,
};
use parlang_core::{
    check_function, core_to_dot, eval_with_fuel, Environment, EvalError, Report, Type,
};

/// Elaborates `program` to Core without running Core Lint: type checks it,
/// then inserts dictionaries and elaborates the translation.
fn elaborate_only(program: &Program) -> Result<Elaborated, String> {
    let mut env = TypeEnv::new();
    let typed = typecheck_program_typed_with_env(program, &mut env)
        .map_err(|e| format!("type error: {e}"))?;
    elaborate_translated(&typed, &env)
}

/// Inserts dictionaries into `typed`, checked in `env`, and elaborates the
/// dictionary-explicit result to Core, without the type-class guard and
/// without Core Lint. A program without classes elaborates exactly as
/// before, because insertion leaves it unchanged.
///
/// # Errors
///
/// `dictionary insertion error: <e>` when insertion fails and
/// `elaboration error: <e>` when elaboration fails.
pub(crate) fn elaborate_translated(
    typed: &TypedProgram,
    env: &TypeEnv,
) -> Result<Elaborated, String> {
    let translated =
        insert_dictionaries(typed, env).map_err(|e| format!("dictionary insertion error: {e}"))?;
    elaborate_program(&translated).map_err(|e| format!("elaboration error: {e}"))
}

/// Elaborates `program` to Core and runs Core Lint, returning the elaborated
/// program together with its synthesized Core type.
fn elaborate_and_lint(program: &Program) -> Result<(Elaborated, Type), String> {
    let elab = elaborate_only(program)?;
    let ty = check_elaborated(&elab).map_err(|e| format!("lint error: {e}"))?;
    Ok((elab, ty))
}

/// Appends a trailing newline to `text` unless it already ends with one.
fn with_newline(mut text: String) -> String {
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// The untyped program the surface evaluator runs for the type-checked
/// `program`: the dictionary translation of `typed`, erased back to an
/// untyped `Program`, when dictionary insertion changed anything or `typed`
/// declares a class (erasure drops `class` declarations, which the surface
/// evaluator rejects); else `program` itself.
///
/// `env` is the type environment `typed` was checked in, after checking.
///
/// # Errors
///
/// `dictionary insertion error: <e>` when insertion fails and
/// `dictionary erasure error: <e>` when erasure fails.
pub fn surface_program(
    program: &Program,
    typed: &TypedProgram,
    env: &TypeEnv,
) -> Result<Program, String> {
    let translated =
        insert_dictionaries(typed, env).map_err(|e| format!("dictionary insertion error: {e}"))?;
    let declares_class = typed
        .decls
        .iter()
        .any(|decl| matches!(decl, TypedDecl::Class { .. }));
    if translated == *typed && !declares_class {
        return Ok(program.clone());
    }
    match erase_program(&translated) {
        Ok(erased) => Ok(erased),
        Err(error) => Err(format!("dictionary erasure error: {error}")),
    }
}

/// Elaborates and Core-Lint-checks `program`, returning the elaborated Core program.
///
/// # Errors
///
/// Returns an error string if `program` fails to type-check, fails to
/// elaborate into Core, or fails Core Lint.
pub fn core_of_program(program: &Program) -> Result<Elaborated, String> {
    elaborate_and_lint(program).map(|(elab, _)| elab)
}

/// Type checks `program` for output (see
/// [`crate::typechecker::typecheck_program_output_with_env`]) in a fresh
/// environment, returning the typed program, its environment and the type
/// of the body itself.
fn typecheck_output(
    program: &Program,
) -> Result<(TypedProgram, TypeEnv, crate::types::Type), String> {
    let mut env = TypeEnv::new();
    let (typed, shown) = crate::typechecker::typecheck_program_output_with_env(program, &mut env)
        .map_err(|e| format!("type error: {e}"))?;
    Ok((typed, env, shown))
}

/// Type checks `program` for output in a fresh environment and returns the
/// program the surface evaluator runs for it (see [`surface_program`])
/// together with the type of the body itself, which
/// [`crate::output::surface_output`] needs to print the result.
///
/// # Errors
///
/// `type error: <e>` when type checking fails, else the errors of
/// [`surface_program`].
pub fn prepare_surface(program: &Program) -> Result<(Program, crate::types::Type), String> {
    let (typed, env, shown) = typecheck_output(program)?;
    let runnable = surface_program(program, &typed, &env)?;
    Ok((runnable, shown))
}

/// Elaborates, lints, and evaluates `program` on the Core VM, returning the
/// program output: the `show` text of the result (see [`crate::output`])
/// with a trailing newline.
///
/// Prelude bindings the program uses are already part of `program` (file
/// mode links the implicit prelude in through [`link_file_imports`]), so no
/// prelude environment is threaded in here. Core `eval` runs on the CEK
/// machine, which does not recurse natively, but type checking, elaboration
/// and Core Lint do, so callers run this on `run_on_evaluator_stack`
/// (file mode, the REPL and `parlang-driver` already do). The output
/// decoder walks string spines iteratively, and the result drops iteratively.
///
/// # Errors
///
/// Returns an error string if `program` fails to type-check (including a
/// result without a `Show` instance), fails to elaborate into Core, fails
/// Core Lint, or fails to evaluate.
pub fn run_core(program: &Program) -> Result<String, String> {
    run_core_with_fuel(program, None)
}

/// Like [`run_core`], but stops the Core machine after `fuel` transitions
/// when `fuel` is `Some`; `None` runs unbounded.
///
/// # Errors
///
/// The errors of [`run_core`], plus `eval error: step limit of N exceeded`
/// when the machine exhausts `fuel` before reaching a value.
pub fn run_core_with_fuel(program: &Program, fuel: Option<usize>) -> Result<String, String> {
    let (typed, env, shown) = typecheck_output(program)?;
    let elab = elaborate_translated(&typed, &env)?;
    check_elaborated(&elab).map_err(|e| format!("lint error: {e}"))?;
    let value = eval_with_fuel(&elab.term, &Environment::new(), fuel)
        .map_err(|e| eval_error_text(&e, fuel))?;
    crate::output::core_output(&value, &shown).map(with_newline)
}

/// Renders a Core evaluation `error` as `eval error: ...`, naming the
/// exhausted budget when `fuel` was set and the machine hit its step limit.
fn eval_error_text(error: &EvalError, fuel: Option<usize>) -> String {
    match (error, fuel) {
        (EvalError::StepLimit, Some(limit)) => {
            format!("eval error: step limit of {limit} exceeded")
        }
        (other, _) => format!("eval error: {other}"),
    }
}

/// Core REPL state kept across inputs: the type environment, the
/// elaboration session and the values of every committed global.
#[derive(Clone, Default)]
pub struct CoreSession {
    /// Types of the committed globals, data types and classes.
    type_env: TypeEnv,
    /// Elaborator state and the Core types of the committed globals.
    elab: ElabSession,
    /// Values of the committed globals.
    values: Environment,
    /// Top-level data type and type alias names declared so far.
    type_names: BTreeSet<String>,
    /// Data constructor names declared so far.
    constructors: BTreeSet<String>,
    /// Opt-in step budget applied afresh to each evaluated global and body;
    /// `None` runs unbounded.
    fuel: Option<usize>,
}

impl CoreSession {
    /// Rejects a top-level data type, type alias or constructor that an
    /// earlier input already declared, with the type checker's messages, and
    /// records the names `program` declares.
    fn declare_types(&mut self, program: &Program) -> Result<(), String> {
        for decl in &program.decls {
            let (name, ctors) = match decl {
                Decl::Data {
                    name, constructors, ..
                } => (name, constructors.as_slice()),
                Decl::TypeAlias { name, .. } => (name, [].as_slice()),
                _ => continue,
            };
            if self.type_names.contains(name) {
                let error = TypeError::DuplicateTypeName(name.clone());
                return Err(format!("type error: {error}"));
            }
            if let Some((ctor, _)) = ctors
                .iter()
                .find(|(ctor, _)| self.constructors.contains(ctor))
            {
                let error = TypeError::DuplicateConstructor(ctor.clone());
                return Err(format!("type error: {error}"));
            }
            self.type_names.insert(name.clone());
            self.constructors
                .extend(ctors.iter().map(|(ctor, _)| ctor.clone()));
        }
        Ok(())
    }

    /// Sets the opt-in step budget: each later evaluated global and body may
    /// take at most `fuel` machine transitions; `None` runs unbounded.
    pub fn set_fuel(&mut self, fuel: Option<usize>) {
        self.fuel = fuel;
    }

    /// Type checks, elaborates, lints and runs REPL input `program` against
    /// what earlier inputs committed, without processing them again. Each
    /// top-level value is linted and evaluated in order, so a
    /// declaration-only input is evaluated too. Returns the rendered value of
    /// the body (`None` without one) and the session to commit.
    ///
    /// # Errors
    ///
    /// The messages of [`run_core`]: `type error: ...`,
    /// `dictionary insertion error: ...`, `elaboration error: ...`,
    /// `lint error: ...` and `eval error: ...`.
    pub fn run_input(&self, program: &Program) -> Result<(Option<String>, CoreSession), String> {
        let mut next = self.clone();
        next.declare_types(program)?;
        let (typed, shown) =
            crate::typechecker::typecheck_program_output_with_env(program, &mut next.type_env)
                .map_err(|e| format!("type error: {e}"))?;
        let translated = insert_dictionaries(&typed, &next.type_env)
            .map_err(|e| format!("dictionary insertion error: {e}"))?;
        let input = next
            .elab
            .elaborate_input(&translated)
            .map_err(|e| format!("elaboration error: {e}"))?;
        for (name, term) in &input.globals {
            let ty = next
                .elab
                .lint(term)
                .map_err(|e| format!("lint error: {e}"))?;
            let value = eval_with_fuel(term, &next.values, next.fuel)
                .map_err(|e| eval_error_text(&e, next.fuel))?;
            next.elab.add_global(name, ty);
            next.values = next.values.extend(name, value);
        }
        let Some(body) = &input.body else {
            return Ok((None, next));
        };
        let core = next
            .elab
            .lint(body)
            .map_err(|e| format!("lint error: {e}"))?;
        if !core.alpha_eq(&input.ty) {
            let surface = input.ty.clone();
            let mismatch = ElabError::TypeMismatch { surface, core };
            return Err(format!("lint error: {mismatch}"));
        }
        let value = eval_with_fuel(body, &next.values, next.fuel)
            .map_err(|e| eval_error_text(&e, next.fuel))?;
        let text = crate::output::core_output(&value, &shown)?;
        Ok((Some(text), next))
    }
}

/// Elaborates `program` to Core and dumps it as text or DOT, skipping Core
/// Lint so a term that fails lint can still be inspected.
///
/// # Errors
///
/// Returns an error string if `program` fails to type-check or fails to
/// elaborate into Core.
pub fn dump_core(program: &Program, dot: bool) -> Result<String, String> {
    let elab = elaborate_only(program)?;
    if dot {
        Ok(with_newline(core_to_dot(&elab.term)))
    } else {
        Ok(with_newline(elab.term.to_text()))
    }
}

/// Elaborates `program` to Core, runs Core Lint, and dumps either a
/// confirmation of the synthesized type or the Core term as DOT.
///
/// # Errors
///
/// Returns an error string if `program` fails to type-check, fails to
/// elaborate into Core, or fails Core Lint.
pub fn dump_lint(program: &Program, dot: bool) -> Result<String, String> {
    let (elab, ty) = elaborate_and_lint(program)?;
    if dot {
        Ok(with_newline(core_to_dot(&elab.term)))
    } else {
        Ok(format!("lint ok: {ty}\n"))
    }
}

/// Elaborates, lints, and traces `program` on the Core VM up to `fuel`
/// transitions, returning a numbered listing of its reductions (or, with
/// `raw` set, of every raw machine transition) followed by the final result.
///
/// One numbered entry may span several lines, because Core term and
/// machine-state text can contain newlines; only the entry's first line
/// carries the `{i}: ` prefix.
///
/// # Errors
///
/// Returns an error string if `program` fails to type-check, fails to
/// elaborate into Core, fails Core Lint, or if tracing/evaluation fails
/// (including exhausting `fuel`).
pub fn trace_core(program: &Program, fuel: usize, raw: bool) -> Result<String, String> {
    let (steps, result) = trace_core_parts(program, fuel, raw)?;
    Ok(steps + &result)
}

/// Like [`trace_core`], but returns the numbered listing and the final
/// `result: <text>` line (with its trailing newline) separately, so a caller
/// can demangle renamed names in the listing while printing the result value
/// verbatim.
///
/// # Errors
///
/// The errors of [`trace_core`].
pub fn trace_core_parts(
    program: &Program,
    fuel: usize,
    raw: bool,
) -> Result<(String, String), String> {
    let mut out = String::new();
    let result = trace_core_to(program, fuel, raw, &mut |entry| out.push_str(entry))?;
    Ok((out, result))
}

/// The `trace error: ...` text for a Core trace or preflight failure.
fn trace_error_text(error: &EvalError, fuel: usize) -> String {
    match error {
        EvalError::StepLimit => format!("trace error: step limit of {fuel} exceeded"),
        other => format!("trace error: {other}"),
    }
}

/// Streams the [`trace_core`] listing of `program` to `emit`, one numbered
/// entry (with its trailing newline) per call, and returns the final
/// `result: <text>` line.
///
/// A preflight runs first, in this order: elaboration and lint, an untraced
/// run under the same `fuel` accounting (so it fails exactly where the trace
/// would), the output type check, and the result text. Only when all of them
/// succeed does any entry reach `emit`, so a failing trace emits nothing.
/// Each step's state is cloned, rendered and dropped, so memory stays
/// bounded by one machine state; the machine runs twice.
///
/// # Errors
///
/// The errors of [`trace_core`], all reported before the first entry.
pub fn trace_core_to(
    program: &Program,
    fuel: usize,
    raw: bool,
    emit: &mut dyn FnMut(&str),
) -> Result<String, String> {
    let elab = core_of_program(program)?;
    let env = Environment::new();
    let value = parlang_core::machine::run(&elab.term, &env, Some(fuel))
        .map_err(|e| trace_error_text(&e, fuel))?;
    // The result line is the program output (TM-8d); `show` reductions
    // neither appear in the listing nor spend `fuel`. A natively printed
    // result is read off the preflight value.
    let (_, _, shown) = typecheck_output(program)?;
    let text = if crate::output::prints_natively(&shown) {
        crate::output::core_output(&value, &shown)?
    } else {
        // A non-native result prints its `show` string, which the traced term
        // (elaborated without the `show` wrapper) does not compute, so it runs
        // once more, untraced and unbounded. It terminates for the built-in
        // and derived `show` (the preflight reached a value within `fuel`); a
        // divergent user `Show` instance would hang here exactly as before.
        run_core(program)?.trim_end_matches('\n').to_string()
    };
    let mut index = 0_usize;
    parlang_core::machine::trace_with(
        &elab.term,
        &env,
        Some(fuel),
        parlang_core::machine::State::clone,
        |kind, state| {
            let entry = if raw {
                format!("{index}: [{kind}] {state}\n")
            } else if kind.is_reduction() || kind == parlang_core::StepKind::Halt {
                format!("{index}: {}\n", state.readback().to_text())
            } else {
                return;
            };
            emit(&entry);
            index += 1;
        },
    )
    .map_err(|e| trace_error_text(&e, fuel))?;
    Ok(format!("result: {text}\n"))
}

/// Elaborates and lints `program`, then checks whether the top-level function
/// `name` is kernel-eligible under the slice-8 predicate (rules `R1`-`R5`).
///
/// Returns `eligible: <name>` plus a newline when the function passes.
///
/// # Errors
///
/// Returns an error string if `program` fails to type-check, elaborate or
/// lint; `kernel-check error: <e>` if the eligibility check itself fails
/// (for example an unknown function); or a `rejected: <name>` header
/// followed by one `  <id> <rule>: <function>: <node>` line per violation.
pub fn kernel_check(program: &Program, name: &str) -> Result<String, String> {
    let elab = core_of_program(program)?;
    let report = check_function(&elab.term, &elab.env, name, &[])
        .map_err(|e| format!("kernel-check error: {e}"))?;
    match report {
        Report::Eligible => Ok(format!("eligible: {name}\n")),
        Report::Rejected(violations) => {
            let mut lines = vec![format!("rejected: {name}")];
            for v in &violations {
                lines.push(format!(
                    "  {} {}: {}: {}",
                    v.rule.id(),
                    v.rule.name(),
                    v.function,
                    v.node
                ));
            }
            Err(lines.join("\n"))
        }
    }
}

/// Load and link the imports of the program in `contents`. Module paths
/// resolve against the root's directory (`root_key`'s directory, or
/// `base_dir` without a key), then `PARLANG_PATH`, then the standard
/// library. Every module outside the standard library also imports the
/// prelude implicitly, and the linked program keeps only the prelude
/// declarations it reaches: a program that uses no prelude name links to
/// exactly its parsed program. Returns `None` when the program has no
/// `import` declaration and does not parse, so the caller reports the parse
/// error exactly as before.
///
/// # Errors
///
/// `module error: <e>` when loading or linking fails.
pub fn link_imports(
    base_dir: &Path,
    root_key: Option<&str>,
    contents: &str,
) -> Result<Option<Linked>, String> {
    if !has_imports(contents) && crate::parse_program(contents).is_err() {
        return Ok(None);
    }
    link_graph(base_dir, root_key, contents).map(Some)
}

/// [`link_imports`] for the program read from the file at `path`: the
/// file's canonical path is the root key, so its imports resolve from its
/// directory and an import leading back to it is a cycle.
///
/// # Errors
///
/// `module error: <e>` when the path cannot be canonicalised or loading or
/// linking fails.
pub fn link_file_imports(path: &Path, contents: &str) -> Result<Option<Linked>, String> {
    if !has_imports(contents) && crate::parse_program(contents).is_err() {
        return Ok(None);
    }
    let canonical = std::fs::canonicalize(path)
        .map_err(|e| format!("module error: cannot resolve {}: {e}", path.display()))?;
    let Some(key) = canonical.to_str() else {
        return Err(format!(
            "module error: {} is not a UTF-8 path",
            path.display()
        ));
    };
    let base_dir = canonical.parent().unwrap_or(&canonical);
    link_graph(base_dir, Some(key), contents).map(Some)
}

/// Whether the program in `contents` parses with at least one `import`.
fn has_imports(contents: &str) -> bool {
    parse_outline(contents).is_ok_and(|outline| {
        outline
            .decls
            .iter()
            .any(|decl| matches!(decl, Decl::Import(_)))
    })
}

/// Load the graph of `contents` from the file system and link it.
fn link_graph(base_dir: &Path, root_key: Option<&str>, contents: &str) -> Result<Linked, String> {
    let source = FsSource::from_env(base_dir);
    let graph =
        load_graph(&source, root_key, contents).map_err(|e| format!("module error: {e}"))?;
    link(&graph).map_err(|e| format!("module error: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prog(src: &str) -> Program {
        crate::parse_program(src).expect("parses")
    }

    /// Times the front-end passes on a program matching a string literal of
    /// `len` characters, linked with the prelude from `dir`. Returns seconds
    /// for `[parse_link, typecheck, dictionaries, elaborate, lint]`. Runs on
    /// the evaluator stack, which also drops every tree; never evaluates or
    /// prints the literal.
    fn time_long_literal_passes(dir: std::path::PathBuf, len: usize) -> [f64; 5] {
        crate::eval::run_on_evaluator_stack(move || {
            let text = format!(
                "match \"{}\" with | Cons _ _ -> 1 | Nil -> 0",
                "a".repeat(len)
            );
            let clock = std::time::Instant::now();
            let linked = link_imports(&dir, None, &text)
                .expect("links")
                .expect("links with the prelude");
            let parse_link = clock.elapsed().as_secs_f64();
            let clock = std::time::Instant::now();
            let mut env = TypeEnv::new();
            let typed =
                typecheck_program_typed_with_env(&linked.program, &mut env).expect("typechecks");
            let typecheck = clock.elapsed().as_secs_f64();
            let clock = std::time::Instant::now();
            let translated = insert_dictionaries(&typed, &env).expect("inserts dictionaries");
            let dictionaries = clock.elapsed().as_secs_f64();
            let clock = std::time::Instant::now();
            let elab = elaborate_program(&translated).expect("elaborates");
            let elaborate = clock.elapsed().as_secs_f64();
            let clock = std::time::Instant::now();
            check_elaborated(&elab).expect("lints");
            let lint = clock.elapsed().as_secs_f64();
            [parse_link, typecheck, dictionaries, elaborate, lint]
        })
        .expect("runs on the evaluator stack")
    }

    /// Prints per-pass timings and the doubling ratio `t(N)/t(N/2)` for
    /// string literals of growing length. Run with `--ignored --nocapture`.
    #[test]
    fn long_string_literal_typechecks_and_lints() {
        let name = format!("parlang-pipeline-{}-long-literal", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).expect("creates the test dir");
        let worker_dir = dir.clone();
        let ok = crate::eval::run_on_evaluator_stack(move || {
            let text = format!(
                "match \"{}\" with | Cons _ _ -> 1 | Nil -> 0",
                "a".repeat(2000)
            );
            let linked = link_imports(&worker_dir, None, &text)
                .expect("links")
                .expect("links with the prelude");
            elaborate_and_lint(&linked.program).is_ok()
        })
        .expect("runs on the evaluator stack");
        assert!(ok);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    #[ignore = "timing harness; run manually with --ignored --nocapture"]
    fn bench_long_string_literal_front_end_passes() {
        let name = format!("parlang-pipeline-{}-bench", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).expect("creates the bench dir");
        let names = [
            "parse_link",
            "typecheck",
            "dictionaries",
            "elaborate",
            "lint",
        ];
        let mut previous: Option<[f64; 5]> = None;
        for len in [500_usize, 1000, 2000, 4000] {
            let times = time_long_literal_passes(dir.clone(), len);
            for (index, pass) in names.iter().enumerate() {
                let ratio = previous.map_or(0.0, |earlier| times[index] / earlier[index]);
                println!(
                    "N={len:>5} {pass:<13} {:>10.4}s ratio {ratio:>6.2}",
                    times[index]
                );
            }
            previous = Some(times);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn link_file_imports_links_a_file_and_its_imports() {
        let name = format!("parlang-pipeline-{}-imports", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("lib.par"), "let double = fun x -> x + x;").unwrap();
        let main = dir.join("main.par");
        let text = "import \"lib.par\";\ndouble 21";
        std::fs::write(&main, text).unwrap();
        let linked = link_file_imports(&main, text)
            .unwrap()
            .expect("main imports lib");
        assert_eq!(run_core(&linked.program), Ok("42\n".to_string()));
        let plain = link_file_imports(&main, "21 + 21")
            .unwrap()
            .expect("links with the prelude");
        assert_eq!(plain.program, prog("21 + 21"));
        assert!(plain.renamed.is_empty());
        assert_eq!(link_file_imports(&main, "21 +"), Ok(None));
        let missing = link_imports(&dir, None, "import \"nope.par\";\n1").unwrap_err();
        let expected = "module error: module \"nope.par\" imported by <input> was not found";
        assert!(missing.starts_with(expected), "{missing}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn link_imports_supplies_the_prelude() {
        let name = format!("parlang-pipeline-{}-prelude", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let text = "match \"hi\" with | Cons c t -> 1 | Nil -> 0";
        let linked = link_imports(&dir, None, text)
            .unwrap()
            .expect("links with the prelude");
        assert_eq!(run_core(&linked.program), Ok("1\n".to_string()));
        let selective = "import \"prelude.par\" (List(..));\nSome 1";
        let err = link_imports(&dir, None, selective).unwrap_err();
        assert_eq!(
            err,
            "module error: <input> uses Some, which is not in scope"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    fn check_trace_shape(out: &str) {
        let lines: Vec<&str> = out.lines().filter(|l| !l.is_empty()).collect();
        assert!(lines[0].starts_with("0: "), "first line: {}", lines[0]);
        assert!(
            lines.iter().any(|l| l.starts_with("1: ")),
            "no line starting with '1: ' in {out}"
        );
        let last = *lines.last().expect("non-empty trace");
        assert_eq!(last, "result: 7");
        assert!(
            lines[..lines.len() - 1].iter().any(|l| l.contains('7')),
            "no pre-result line contains 7 in {out}"
        );
    }

    #[test]
    fn run_core_arithmetic() {
        assert_eq!(run_core(&prog("1 + 2 * 3")), Ok("7\n".to_string()));
    }

    #[test]
    fn run_core_polymorphic_tuple() {
        assert_eq!(
            run_core(&prog("let id = fun x -> x in (id 1, id true)")),
            Ok("(1, true)\n".to_string())
        );
    }

    #[test]
    fn run_core_string() {
        let src = "data List a = Nil | Cons a (List a) ;\nlet keep = fun s -> s in keep \"ab\"";
        assert_eq!(run_core(&prog(src)), Ok("\"ab\"\n".to_string()));
    }

    /// Declares the `List` type string literals have.
    const STRING_LIST: &str = "data List a = Nil | Cons a (List a);\n";

    /// `Red` and `Green` with a user `Show` instance.
    const COLOR_SHOW: &str = "data Color = Red | Green;\ninstance Show Color where { show = fun c -> (match c with | Red -> \"Red\" | Green -> \"Green\") };\n";

    /// A surface `List Char` value as a Rust string.
    fn surface_text(value: &crate::Value) -> Option<String> {
        let mut out = String::new();
        let mut current = value;
        loop {
            let crate::Value::Variant(ctor, args) = current else {
                return None;
            };
            match (ctor.as_str(), &args[..]) {
                ("Nil", []) => return Some(out),
                ("Cons", [crate::Value::Char(c), rest]) => {
                    out.push(*c);
                    current = rest;
                }
                _ => return None,
            }
        }
    }

    /// A Core `List Char` value as a Rust string.
    fn core_text(value: &parlang_core::Value) -> Option<String> {
        let mut out = String::new();
        let mut current = value;
        loop {
            let parlang_core::Value::Con(ctor, args) = current else {
                return None;
            };
            match (ctor.as_str(), &args[..]) {
                ("Nil", []) => return Some(out),
                ("Cons", [parlang_core::Value::Char(c), rest]) => {
                    out.push(*c);
                    current = rest;
                }
                _ => return None,
            }
        }
    }

    /// `src` after `STRING_LIST`, type-checked and dictionary-translated.
    fn translated_show(src: &str) -> TypedProgram {
        let program = prog(&format!("{STRING_LIST}{src}"));
        let mut env = TypeEnv::new();
        let typed = typecheck_program_typed_with_env(&program, &mut env).expect("type checks");
        insert_dictionaries(&typed, &env).expect("dictionaries inserted")
    }

    /// The `List Char` result of `translated` on the surface evaluator
    /// (erased) and on Core (elaborated and linted); the two must agree.
    fn string_result(translated: &TypedProgram) -> String {
        let erased = erase_program(translated).expect("erases");
        let surface_value =
            crate::eval_program(&erased, &crate::Environment::new()).expect("surface evaluates");
        let elab = elaborate_program(translated).expect("elaborates");
        let checked = check_elaborated(&elab);
        assert!(checked.is_ok(), "{checked:?}\n{}", elab.term.to_text());
        let core_value =
            eval_with_fuel(&elab.term, &Environment::new(), None).expect("Core evaluates");
        let text = surface_text(&surface_value);
        assert_eq!(text, core_text(&core_value), "surface {surface_value}");
        text.expect("a string result")
    }

    /// `translated` with its body replaced by the `$showList` field of the
    /// dictionary `dict` (of `Show elem`) applied to the list of `items`.
    fn with_show_list(
        mut translated: TypedProgram,
        dict: &str,
        elem: &crate::types::Type,
        items: Vec<crate::typed_ast::TypedExpr>,
    ) -> TypedProgram {
        use crate::typed_ast::{TypedExpr, TypedExprKind};
        use crate::types::Type as SurfaceType;
        let list_ty = SurfaceType::SumType("List".to_string(), vec![elem.clone()]);
        let string_ty = SurfaceType::SumType("List".to_string(), vec![SurfaceType::Char]);
        let nil = TypedExpr {
            kind: TypedExprKind::Constructor("Nil".to_string(), Vec::new()),
            ty: list_ty.clone(),
        };
        let list = items.into_iter().rev().fold(nil, |tail, item| TypedExpr {
            kind: TypedExprKind::Constructor("Cons".to_string(), vec![item, tail]),
            ty: list_ty.clone(),
        });
        let dictionary = TypedExpr {
            kind: TypedExprKind::Var(dict.to_string(), Vec::new()),
            ty: SurfaceType::SumType("$Dict_Show".to_string(), vec![elem.clone()]),
        };
        let select = TypedExpr {
            kind: TypedExprKind::FieldAccess(Box::new(dictionary), "$showList".to_string()),
            ty: SurfaceType::Fun(Box::new(list_ty), Box::new(string_ty.clone())),
        };
        translated.body = Some(TypedExpr {
            kind: TypedExprKind::App(Box::new(select), Box::new(list)),
            ty: string_ty.clone(),
        });
        translated.ty = string_ty;
        translated
    }

    #[test]
    fn builtin_show_runs_on_both_evaluators() {
        let cases = [
            ("show 42", "42"),
            ("show (0 - 3)", "-3"),
            ("show 1.0", "1.0"),
            ("show 2.5", "2.5"),
            ("show 'a'", "'a'"),
            ("show '\\n'", "'\\n'"),
            ("show true", "true"),
            ("show false", "false"),
            ("show (compare 1 2)", "LT"),
            ("show (compare 2 1)", "GT"),
            ("show ()", "()"),
            (
                "let f = fun x -> show x;\nlet both = fun b -> if b then f 1 else f 'c';\nboth false",
                "'c'",
            ),
            (
                "let f = fun x -> show x;\nlet g = fun n -> f (n + 1);\ng 41",
                "42",
            ),
        ];
        for (src, expected) in cases {
            assert_eq!(string_result(&translated_show(src)), expected, "{src}");
        }
        let user = format!("{COLOR_SHOW}show Green");
        assert_eq!(string_result(&translated_show(&user)), "Green");
    }

    #[test]
    fn show_list_renders_lists_on_both_evaluators() {
        use crate::typed_ast::{TypedExpr, TypedExprKind};
        use crate::types::Type as SurfaceType;
        let leaf = |kind, ty| TypedExpr { kind, ty };
        let ints = vec![
            leaf(TypedExprKind::Int(1), SurfaceType::Int),
            leaf(TypedExprKind::Int(2), SurfaceType::Int),
        ];
        let int_dict = "$dict_Show_Int";
        let listed = with_show_list(translated_show("show 0"), int_dict, &SurfaceType::Int, ints);
        assert_eq!(string_result(&listed), "[1, 2]");
        let empty = with_show_list(
            translated_show("show 0"),
            int_dict,
            &SurfaceType::Int,
            Vec::new(),
        );
        assert_eq!(string_result(&empty), "[]");
        let chars = ['h', 'i', '"']
            .into_iter()
            .map(|c| leaf(TypedExprKind::Char(c), SurfaceType::Char))
            .collect();
        let quoted = with_show_list(
            translated_show("show 'x'"),
            "$dict_Show_Char",
            &SurfaceType::Char,
            chars,
        );
        assert_eq!(string_result(&quoted), "\"hi\\\"\"");
        let color = SurfaceType::SumType("Color".to_string(), Vec::new());
        let ctor = |name: &str| {
            leaf(
                TypedExprKind::Constructor(name.to_string(), Vec::new()),
                color.clone(),
            )
        };
        let colors = with_show_list(
            translated_show(&format!("{COLOR_SHOW}show Red")),
            "$dict_Show_Color",
            &color,
            vec![ctor("Red"), ctor("Green")],
        );
        assert_eq!(string_result(&colors), "[Red, Green]");
    }

    #[test]
    fn show_errors_are_type_errors_and_core_renders_strings() {
        let function = run_core(&prog(&format!("{STRING_LIST}show (fun x -> x)")));
        assert!(
            function
                .as_ref()
                .is_err_and(|e| e.starts_with("type error: no instance for Show")),
            "{function:?}"
        );
        let missing = run_core(&prog("show 42"));
        assert!(
            missing
                .as_ref()
                .is_err_and(|e| e.starts_with("type error: show needs a string type")),
            "{missing:?}"
        );
        let duplicate = run_core(&prog("class Show a where { display : a -> Int };\n0"));
        assert_eq!(
            duplicate,
            Err("type error: Duplicate class: Show".to_string())
        );
        let shown = run_core(&prog(&format!("{STRING_LIST}show 42")));
        assert_eq!(shown, Ok("\"42\"\n".to_string()));
    }

    #[test]
    fn core_session_shows_across_inputs() {
        let outputs = session_outputs(&[
            "data List a = Nil | Cons a (List a);",
            "show 1",
            "show true",
            "let f = fun x -> show x;",
            "f 7",
        ]);
        assert_eq!(outputs[1].as_deref(), Some("\"1\""));
        assert_eq!(outputs[2].as_deref(), Some("\"true\""));
        assert_eq!(outputs[3], None);
        assert_eq!(outputs[4].as_deref(), Some("\"7\""));
    }

    #[test]
    fn lists_show_on_both_evaluators() {
        let boxed = "data Box a = MkBox a;\ninstance Show a => Show (Box a) where { show = fun b -> (match b with | MkBox x -> show (Cons x Nil)) };\nshow (MkBox 5)";
        let cases = [
            ("show \"hi\"", "\"hi\""),
            ("show (Cons 1 (Cons 2 Nil))", "[1, 2]"),
            (
                "show (Cons (Cons 1 Nil) (Cons (Cons 2 (Cons 3 Nil)) Nil))",
                "[[1], [2, 3]]",
            ),
            ("show (Cons \"a\" (Cons \"b\" Nil))", "[\"a\", \"b\"]"),
            ("let g = fun xs -> show xs;\ng (Cons 1 Nil)", "[1]"),
            ("let f = fun x -> show (Cons x Nil);\nf 'c'", "\"c\""),
            (boxed, "[5]"),
        ];
        for (src, expected) in cases {
            assert_eq!(string_result(&translated_show(src)), expected, "{src}");
        }
        let quoted = run_core(&prog(&format!("{STRING_LIST}show \"hi\"")));
        assert_eq!(quoted, Ok("\"\\\"hi\\\"\"\n".to_string()));
    }

    #[test]
    fn strings_show_natively_on_both_evaluators() {
        use crate::typed_ast::{TypedExpr, TypedExprKind};
        use crate::types::Type as SurfaceType;
        assert_eq!(
            string_result(&translated_show("let s : List Char = \"\";\nshow s")),
            "\"\""
        );
        let chars = ['a', '"', '\\', '\n', '\t', '\r', '\'']
            .into_iter()
            .map(|c| TypedExpr {
                kind: TypedExprKind::Char(c),
                ty: SurfaceType::Char,
            })
            .collect();
        let escaped = with_show_list(
            translated_show("show 'x'"),
            "$dict_Show_Char",
            &SurfaceType::Char,
            chars,
        );
        assert_eq!(string_result(&escaped), "\"a\\\"\\\\\\n\\t\\r'\"");
    }

    #[test]
    fn tuples_and_records_show_on_both_evaluators() {
        let cases = [
            ("show (1, true)", "(1, true)"),
            ("show (1, \"a\", 'c')", "(1, \"a\", 'c')"),
            ("show { y: false, x: 1 }", "{x: 1, y: false}"),
            (
                "show (Cons (1, true) (Cons (2, false) Nil))",
                "[(1, true), (2, false)]",
            ),
            ("show ((1, 2), { a: (Cons 1 Nil) })", "((1, 2), {a: [1]})"),
            ("show { name: \"ab\", age: 3 }", "{age: 3, name: \"ab\"}"),
            (
                "let f = fun a -> fun b -> show (a, b);\nf 'x' ()",
                "('x', ())",
            ),
        ];
        for (src, expected) in cases {
            assert_eq!(string_result(&translated_show(src)), expected, "{src}");
        }
        let pair = run_core(&prog(&format!("{STRING_LIST}show (1, true)")));
        assert_eq!(pair, Ok("\"(1, true)\"\n".to_string()));
        let function = run_core(&prog(&format!("{STRING_LIST}show (1, fun x -> x)")));
        assert!(
            function
                .as_ref()
                .is_err_and(|e| e.starts_with("type error: no instance for Show")),
            "{function:?}"
        );
    }

    #[test]
    fn core_session_shows_tuples_and_records_across_inputs() {
        let outputs = session_outputs(&[
            "data List a = Nil | Cons a (List a);",
            "show (1, 'a')",
            "let f = fun x -> show { b: x, a: (x, x) };",
            "f true",
            "show (Cons (1, 2) Nil)",
        ]);
        assert_eq!(outputs[1].as_deref(), Some("\"(1, 'a')\""));
        assert_eq!(outputs[2], None);
        assert_eq!(
            outputs[3].as_deref(),
            Some("\"{a: (true, true), b: true}\"")
        );
        assert_eq!(outputs[4].as_deref(), Some("\"[(1, 2)]\""));
    }

    #[test]
    fn core_session_shows_lists_across_inputs() {
        let outputs = session_outputs(&[
            "data List a = Nil | Cons a (List a);",
            "show (Cons 1 (Cons 2 Nil))",
            "let f = fun x -> show (Cons x Nil);",
            "f \"ab\"",
            "show \"hi\"",
        ]);
        assert_eq!(outputs[1].as_deref(), Some("\"[1, 2]\""));
        assert_eq!(outputs[2], None);
        assert_eq!(outputs[3].as_deref(), Some("\"[\\\"ab\\\"]\""));
        assert_eq!(outputs[4].as_deref(), Some("\"\\\"hi\\\"\""));
    }

    /// Data types deriving `Eq`, `Ord` and `Show`: a parametric recursive
    /// type, an option-like type, a two-field type, a nullary enum used as
    /// a field, and a type with an `Ordering` field.
    const DERIVED: &str = "data T a = A | B a (T a) deriving (Eq, Ord, Show);\n\
        data Opt a = No | So a deriving (Eq, Ord, Show);\n\
        data P = P Int Bool deriving Show;\n\
        data Color = Red | Green deriving (Eq, Ord, Show);\n\
        data Pix = Pix Color Int deriving (Eq, Ord, Show);\n\
        data Ev = Ev Ordering deriving (Eq, Ord, Show);\n";

    #[test]
    fn derived_instances_run_on_both_evaluators() {
        let cases = [
            ("show (So 1)", "So 1"),
            ("show (So (So 1))", "So (So 1)"),
            ("show (So (0 - 1))", "So (-1)"),
            ("show (So (1, 2))", "So (1, 2)"),
            ("show Red", "Red"),
            ("show (So Red)", "So Red"),
            ("show (So \"a\")", "So \"a\""),
            ("show (So (Cons 1 (Cons 2 Nil)))", "So [1, 2]"),
            ("show (So 1, 2)", "(So 1, 2)"),
            ("show (Cons (So 1) Nil)", "[So 1]"),
            ("show (P 1 true)", "P 1 true"),
            ("show (B 1 (B 2 A))", "B 1 (B 2 A)"),
            ("show (So (compare 2 1))", "So GT"),
            ("show (Pix Green 3)", "Pix Green 3"),
            ("show (B 1 (B 2 A) == B 1 (B 2 A))", "true"),
            ("show (B 1 A == B 1 (B 2 A))", "false"),
            ("show (So 1 != No)", "true"),
            ("show (So (B 1 A) == So (B 1 A))", "true"),
            ("show (compare (B 1 A) (B 2 A))", "LT"),
            ("show (compare (B 2 A) (B 2 (B 1 A)))", "LT"),
            ("show (compare (So 3) No)", "GT"),
            ("show (compare (So 3) (So 3))", "EQ"),
            ("show (So 1 < So 2)", "true"),
            ("show (B 3 A > B 2 (B 9 A))", "true"),
            ("show (compare (Pix Red 9) (Pix Green 0))", "LT"),
            ("show (Pix Green 1 == Pix Green 1)", "true"),
            ("show (Ev LT)", "Ev LT"),
            ("show (Ev LT == Ev LT)", "true"),
            ("show (compare (Ev GT) (Ev EQ))", "GT"),
        ];
        for (src, expected) in cases {
            let translated = translated_show(&format!("{DERIVED}{src}"));
            assert_eq!(string_result(&translated), expected, "{src}");
        }
    }

    /// Type aliases in data payloads expand at declaration time, so the
    /// types run and derive `Eq`, `Ord` and `Show` on both evaluators.
    #[test]
    fn alias_payloads_run_on_both_evaluators() {
        let decls = "type Name = Int;\ntype Flag = Int;\ntype Step = Int -> Int;\n\
            data Rec = Rec Name Flag deriving (Eq, Ord, Show);\n\
            data Op = Op Step;\n";
        let cases = [
            ("show (Rec 3 7)", "Rec 3 7"),
            ("show (Rec 1 5 == Rec 1 5)", "true"),
            ("show (compare (Rec 1 5) (Rec 2 4))", "LT"),
            ("show (match Op (fun n -> n + 1) with | Op f -> f 41)", "42"),
        ];
        for (src, expected) in cases {
            let translated = translated_show(&format!("{decls}{src}"));
            assert_eq!(string_result(&translated), expected, "{src}");
        }
    }

    /// `()` in a data payload and in annotations runs on both evaluators.
    #[test]
    fn unit_type_annotations_run_on_both_evaluators() {
        let src = "data Box = B () Int deriving (Show);\n\
            let unbox = fun (b : Box) -> (match b with | B u n -> n);\n\
            let ignore = fun (u : ()) -> 1;\n\
            show (B () (unbox (B () 2) + ignore ()))";
        assert_eq!(string_result(&translated_show(src)), "B () 3");
    }

    #[test]
    fn ordering_compares_on_both_evaluators() {
        let cases = [
            ("show (compare 1 2 == LT)", "true"),
            ("show (compare LT GT)", "LT"),
            ("show (compare GT GT)", "EQ"),
            ("show (GT > EQ)", "true"),
            ("show (EQ != EQ)", "false"),
        ];
        for (src, expected) in cases {
            assert_eq!(string_result(&translated_show(src)), expected, "{src}");
        }
    }

    #[test]
    fn structural_eq_and_ord_run_on_both_evaluators() {
        let cases = [
            ("show ((1, 2) == (1, 2))", "true"),
            ("show ((1, 'a') != (1, 'b'))", "true"),
            ("show ({ x: 1, y: 2 } == { y: 2, x: 1 })", "true"),
            ("show ({ x: 1, y: 2 } == { x: 1, y: 3 })", "false"),
            ("show (compare (1, 2) (1, 3))", "LT"),
            ("show (compare { b: 1, a: 2 } { b: 0, a: 3 })", "LT"),
            ("show (compare (2, 'a') (2, 'a'))", "EQ"),
            ("show (compare (1, 2, 3) (1, 2, 0))", "GT"),
            ("show ((2, 1) > (1, 5))", "true"),
            ("show (((1, 2), 3) <= ((1, 2), 3))", "true"),
            ("show ((1, { p: 'x' }) < (1, { p: 'y' }))", "true"),
            ("show (() == ())", "true"),
            ("show (compare () ())", "EQ"),
            ("show ((1, ()) < (2, ()))", "true"),
            ("show ((true, 1) == (true, 1))", "true"),
            ("show ((1.5, LT) >= (1.5, GT))", "false"),
            (
                "let swapped = fun a -> fun b -> (a, b) == (b, a);\nshow (swapped 1 2)",
                "false",
            ),
            (
                "let swapped = fun a -> fun b -> (a, b) == (b, a);\nshow (swapped 'c' 'c')",
                "true",
            ),
            (
                "data W a = W a deriving (Eq, Ord);\nshow (W (1, 2) < W (1, 3))",
                "true",
            ),
            (
                "data W a = W a deriving (Eq, Ord);\nshow (compare (W ({ k: () })) (W ({ k: () })))",
                "EQ",
            ),
            (
                "data Unit = U deriving (Eq, Ord, Show);\nshow (U == U, () == (), compare U U, compare () ())",
                "(true, true, EQ, EQ)",
            ),
        ];
        for (src, expected) in cases {
            assert_eq!(string_result(&translated_show(src)), expected, "{src}");
        }
    }

    #[test]
    fn core_session_compares_structurally_across_inputs() {
        let outputs = session_outputs(&[
            "data List a = Nil | Cons a (List a);",
            "let samePair = fun a -> fun b -> (a, b) == (b, a);",
            "show (samePair 3 3, samePair 'x' 'y')",
            "show (compare (1, ()) (1, ()), { k: 'a' } < { k: 'b' })",
        ]);
        assert_eq!(outputs[1], None);
        assert_eq!(outputs[2].as_deref(), Some("\"(true, false)\""));
        assert_eq!(outputs[3].as_deref(), Some("\"(EQ, true)\""));
    }

    #[test]
    fn core_session_keeps_a_user_unit_apart_from_the_unit_type() {
        let outputs = session_outputs(&[
            "data List a = Nil | Cons a (List a);",
            "data Unit = U deriving (Eq);",
            "show (U == U, () == ())",
        ]);
        assert_eq!(outputs[1], None);
        assert_eq!(outputs[2].as_deref(), Some("\"(true, true)\""));
    }

    #[test]
    fn core_session_derives_across_inputs() {
        let outputs = session_outputs(&[
            "data List a = Nil | Cons a (List a);",
            "data Opt a = No | So a deriving (Eq, Ord, Show);",
            "show (So (So (0 - 1)))",
            "show (So 1 == So 1, compare No (So 2))",
        ]);
        assert_eq!(outputs[1], None);
        assert_eq!(outputs[2].as_deref(), Some("\"So (So (-1))\""));
        assert_eq!(outputs[3].as_deref(), Some("\"(true, LT)\""));
    }

    #[test]
    fn derived_instances_of_imported_types_run_on_core() {
        let name = format!("parlang-pipeline-{}-deriving", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let lib = "data Pt = Pt Int Int deriving (Eq, Ord, Show);";
        std::fs::write(dir.join("lib.par"), lib).unwrap();
        let text = "import qualified \"lib.par\" as L;\ndata Pt = Pt;\n(show (L.Pt 1 (0 - 2)), L.Pt 1 2 == L.Pt 1 2)";
        let linked = link_imports(&dir, None, text)
            .unwrap()
            .expect("links with lib");
        assert_eq!(
            run_core(&linked.program),
            Ok("(\"Pt 1 (-2)\", true)\n".to_string())
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Runs `inputs` one after another on one Core session, committing
    /// each, and returns their outputs (`None` for declaration-only inputs).
    fn session_outputs(inputs: &[&str]) -> Vec<Option<String>> {
        let mut session = CoreSession::default();
        inputs
            .iter()
            .map(|input| {
                let (output, next) = session.run_input(&prog(input)).unwrap();
                session = next;
                output
            })
            .collect()
    }

    #[test]
    fn core_session_runs_inputs_against_committed_state() {
        let outputs = session_outputs(&[
            "let id = fun x -> x;",
            "data Color = Red | Green;",
            "let pick = fun c -> (match c with | Red -> 1 | Green -> 2);",
            "(id (pick Green), id true)",
        ]);
        assert_eq!(outputs[..3], [None, None, None]);
        assert_eq!(outputs[3].as_deref(), Some("(2, true)"));
    }

    #[test]
    fn core_session_carries_classes_and_constrained_bindings() {
        let outputs = session_outputs(&[
            "class Size a where { size : a -> Int };",
            "instance Size Bool where { size = fun b -> if b then 1 else 0 };",
            "let twice = fun x -> size x + size x;",
            "twice true",
            "let same = fun x -> fun y -> x == y;",
            "same 'a' 'a'",
            "instance Size Int where { size = fun n -> n };",
            "let both = fun x -> fun y -> size x + size y;",
            "both true 5",
        ]);
        assert_eq!(outputs[3].as_deref(), Some("2"));
        assert_eq!(outputs[5].as_deref(), Some("true"));
        assert_eq!(outputs[8].as_deref(), Some("6"));
    }

    #[test]
    fn core_session_rejects_redeclared_types_and_constructors() {
        let first = prog("data Color = Red | Green;");
        let (_, session) = CoreSession::default().run_input(&first).unwrap();
        let duplicate = session.run_input(&prog("data Color = Blue;")).err();
        let expected = "type error: Duplicate type name: Color";
        assert_eq!(duplicate.as_deref(), Some(expected));
        let alias = session.run_input(&prog("type Color = Int;")).err();
        assert_eq!(alias.as_deref(), Some(expected));
        let reused = session.run_input(&prog("data Shade = Red;")).err();
        let expected = "type error: Duplicate constructor: Red";
        assert_eq!(reused.as_deref(), Some(expected));
        assert!(session.run_input(&prog("data Shade = Dark;")).is_ok());
    }

    #[test]
    fn core_session_elaborates_only_the_new_input() {
        let first = prog("let a = 1;\nlet b = 2;");
        let (_, session) = CoreSession::default().run_input(&first).unwrap();
        let mut env = session.type_env.clone();
        let typed = typecheck_program_typed_with_env(&prog("let c = a + b;\nc"), &mut env).unwrap();
        let translated = insert_dictionaries(&typed, &env).unwrap();
        let input = session.elab.clone().elaborate_input(&translated).unwrap();
        assert_eq!(input.globals.len(), 1);
        assert_eq!(input.globals[0].0, "c");
        let (output, _) = session.run_input(&prog("let c = a + b;\nc")).unwrap();
        assert_eq!(output.as_deref(), Some("3"));
        let failed = session.run_input(&prog("let x = 1 / 0;"));
        assert_eq!(
            failed.err().as_deref(),
            Some("eval error: division by zero")
        );
    }

    #[test]
    fn output_defaults_and_derived_show_run_on_both_evaluators() {
        let decls = "data List a = Nil | Cons a (List a);\n\
            data Option a = None | Some a deriving (Show);\n\
            data C = R | G deriving (Show);\n";
        let cases = [
            ("Nil", "[]"),
            ("None", "None"),
            ("(Nil, None)", "([], None)"),
            ("G", "G"),
        ];
        for (body, expected) in cases {
            let src = format!("{decls}{body}");
            assert_eq!(run_core(&prog(&src)), Ok(format!("{expected}\n")), "{src}");
            let (runnable, shown) = prepare_surface(&prog(&src)).expect("surface program");
            let value = crate::eval_program(&runnable, &crate::Environment::new())
                .expect("surface evaluates");
            let surface = crate::output::surface_output(&value, &shown);
            assert_eq!(surface, Ok(expected.to_string()), "{src}");
        }
    }

    #[test]
    fn run_core_type_error() {
        let result = run_core(&prog("1 + true"));
        assert!(matches!(result, Err(ref e) if e.starts_with("type error: ")));
    }

    #[test]
    fn core_runs_type_classes() {
        assert_eq!(run_core(&prog("eq 1 2")), Ok("false\n".to_string()));
        assert!(dump_core(&prog("eq 1 2"), false).is_ok());
        assert_eq!(
            run_core(&prog("class Describe a where { describe : a -> Int };\n0")),
            Ok("0\n".to_string())
        );
        assert_eq!(run_core(&prog("1 == 2")), Ok("false\n".to_string()));
    }

    #[test]
    fn dump_core_text_identity() {
        let result = dump_core(&prog("(fun x -> x) 100"), false).expect("dump ok");
        assert!(result.contains("100"));
        assert!(result.ends_with('\n'));
    }

    #[test]
    fn dump_core_dot() {
        let result = dump_core(&prog("(fun x -> x) 100"), true).expect("dump ok");
        assert!(result.contains("digraph"));
    }

    #[test]
    fn dump_lint_text() {
        assert_eq!(
            dump_lint(&prog("1 + 2"), false),
            Ok("lint ok: Int\n".to_string())
        );
    }

    #[test]
    fn trace_core_reductions() {
        let out = trace_core(&prog("1 + 2 * 3"), 10_000, false).expect("trace ok");
        check_trace_shape(&out);
    }

    #[test]
    fn trace_core_raw() {
        let out = trace_core(&prog("1 + 2 * 3"), 10_000, true).expect("trace ok");
        let lines: Vec<&str> = out.lines().filter(|l| !l.is_empty()).collect();
        assert!(lines[0].starts_with("0: ["));
        assert!(lines.iter().any(|l| l.starts_with("1: [")));
        let last = *lines.last().expect("non-empty trace");
        assert_eq!(last, "result: 7");
    }

    #[test]
    fn trace_core_exact_reductions() {
        assert_eq!(
            trace_core(&prog("1 + 2"), 10_000, false),
            Ok("0: +(1, 2)\n1: 3\nresult: 3\n".to_string())
        );
    }

    #[test]
    fn trace_core_exact_raw() {
        let expected = concat!(
            "0: [push] <eval +(1, 2) | kont: []>\n",
            "1: [construct] <eval 1 | kont: [PrimArgs(+, [], [2])]>\n",
            "2: [push] <return 1 | kont: [PrimArgs(+, [], [2])]>\n",
            "3: [construct] <eval 2 | kont: [PrimArgs(+, [1], [])]>\n",
            "4: [delta] <return 2 | kont: [PrimArgs(+, [1], [])]>\n",
            "5: [halt] <return 3 | kont: []>\n",
            "result: 3\n",
        );
        assert_eq!(
            trace_core(&prog("1 + 2"), 10_000, true),
            Ok(expected.to_string())
        );
    }

    #[test]
    fn trace_core_fuel_boundary() {
        // Five transitions plus the halting step need exactly six units of fuel.
        assert_eq!(
            trace_core(&prog("1 + 2"), 6, false),
            Ok("0: +(1, 2)\n1: 3\nresult: 3\n".to_string())
        );
        assert_eq!(
            trace_core(&prog("1 + 2"), 5, false),
            Err("trace error: step limit of 5 exceeded".to_string())
        );
    }

    /// The preflight fails before any entry is streamed, for both views, and
    /// a successful stream matches `trace_core_parts`.
    #[test]
    fn trace_core_to_emits_nothing_on_step_limit() {
        for raw in [false, true] {
            let mut entries = Vec::new();
            let outcome = trace_core_to(&prog("1 + 2"), 5, raw, &mut |entry| {
                entries.push(entry.to_string());
            });
            assert_eq!(
                outcome,
                Err("trace error: step limit of 5 exceeded".to_string())
            );
            assert!(entries.is_empty(), "entries were: {entries:?}");
            let mut streamed = String::new();
            let result = trace_core_to(&prog("1 + 2"), 6, raw, &mut |entry| {
                streamed.push_str(entry);
            });
            assert_eq!(result, Ok("result: 3\n".to_string()));
            assert_eq!(
                trace_core_parts(&prog("1 + 2"), 6, raw),
                Ok((streamed, "result: 3\n".to_string()))
            );
        }
    }

    #[test]
    fn trace_core_step_limit() {
        assert_eq!(
            trace_core(&prog("1 + 2 * 3"), 1, false),
            Err("trace error: step limit of 1 exceeded".to_string())
        );
    }

    /// `trace_core_parts` returns the `trace_core` text split into the
    /// listing and the `result:` line, for native and non-native results.
    #[test]
    fn trace_core_parts_split_the_trace_text() {
        for raw in [false, true] {
            let (steps, result) = trace_core_parts(&prog("1 + 2"), 10_000, raw).expect("trace ok");
            assert_eq!(result, "result: 3\n");
            let joined = trace_core(&prog("1 + 2"), 10_000, raw);
            assert_eq!(joined, Ok(format!("{steps}{result}")));
        }
        let src = format!("{STRING_LIST}\"ab\"");
        let (_, shown) = trace_core_parts(&prog(&src), 10_000, false).expect("trace ok");
        assert_eq!(shown, "result: \"ab\"\n");
    }

    #[test]
    fn run_core_with_fuel_stops_a_divergent_program() {
        let src = "let spin = rec f -> fun n -> if n < 0 then 0 else f (n + 1);\nspin 0";
        assert_eq!(
            run_core_with_fuel(&prog(src), Some(1000)),
            Err("eval error: step limit of 1000 exceeded".to_string())
        );
        assert_eq!(
            run_core_with_fuel(&prog("1 + 2"), Some(1000)),
            Ok("3\n".to_string())
        );
        assert_eq!(
            run_core_with_fuel(&prog("1 + 2"), None),
            Ok("3\n".to_string())
        );
    }

    #[test]
    fn core_session_fuel_stops_a_divergent_input() {
        let src = "let spin = rec f -> fun n -> if n < 0 then 0 else f (n + 1);\nspin 0";
        let mut session = CoreSession::default();
        session.set_fuel(Some(1000));
        let outcome = session.run_input(&prog(src)).map(|(text, _)| text);
        assert_eq!(
            outcome,
            Err("eval error: step limit of 1000 exceeded".to_string())
        );
        let fine = session.run_input(&prog("1 + 2")).map(|(text, _)| text);
        assert_eq!(fine, Ok(Some("3".to_string())));
    }

    #[test]
    fn kernel_check_eligible_function() {
        let out = kernel_check(&prog("let inc = fun x -> x + 1;\n0"), "inc");
        assert_eq!(out, Ok("eligible: inc\n".to_string()));
    }

    #[test]
    fn kernel_check_rejects_recursion() {
        let src = "let factorial = rec f -> fun n ->\n  if n == 0 then 1 else n * f (n - 1);\n0";
        let err = kernel_check(&prog(src), "factorial").expect_err("rejected");
        assert!(err.starts_with("rejected: factorial\n"), "{err}");
        assert!(
            err.contains("  R3 recursion: factorial: (f -(n, 1))"),
            "{err}"
        );
        assert!(!err.ends_with('\n'), "{err}");
    }

    /// The verdict of a `kernel_check` outcome: whether it is eligible, and
    /// the rule ids (`R1` to `R5`) its report names, in report order.
    fn kernel_verdict(outcome: &Result<String, String>) -> (bool, Vec<String>) {
        let text = match outcome {
            Ok(report) | Err(report) => report,
        };
        let rules = text
            .lines()
            .filter_map(|line| line.trim_start().split(' ').next())
            .filter(|word| word.len() == 2 && word.starts_with('R'))
            .map(str::to_string)
            .collect();
        (outcome.is_ok(), rules)
    }

    #[test]
    fn kernel_check_treats_composition_like_its_desugaring() {
        let base = "let inc = fun x -> x + 1;\nlet dbl = fun x -> x * 2;\n";
        let sugared = format!("{base}let h = inc . dbl;\n0");
        let by_hand = format!("{base}let h = (fun f -> fun g -> fun x -> f (g x)) inc dbl;\n0");
        let sugar_verdict = kernel_verdict(&kernel_check(&prog(&sugared), "h"));
        let hand_verdict = kernel_verdict(&kernel_check(&prog(&by_hand), "h"));
        let predicted = (false, vec!["R2".to_string(); 3]);
        assert_eq!(sugar_verdict, predicted);
        assert_eq!(hand_verdict, predicted);
        assert_eq!(sugar_verdict, hand_verdict);
    }

    #[test]
    fn kernel_check_unknown_function() {
        assert_eq!(
            kernel_check(&prog("1"), "nope"),
            Err("kernel-check error: unknown function: nope".to_string())
        );
    }

    /// `src` parsed, and the program `surface_program` selects for it.
    fn surface(src: &str) -> (Program, Program) {
        let program = prog(src);
        let mut env = TypeEnv::new();
        let typed =
            crate::typecheck_program_typed_with_env(&program, &mut env).expect("type checks");
        let runnable = surface_program(&program, &typed, &env).expect("surface program");
        (program, runnable)
    }

    #[test]
    fn surface_program_keeps_programs_without_dictionaries() {
        for src in ["1 + 2", "1 == 2", "let id = fun x -> x; id 3"] {
            let (program, runnable) = surface(src);
            assert_eq!(runnable, program, "{src}");
        }
    }

    #[test]
    fn surface_program_erases_inserted_dictionaries() {
        let (program, runnable) = surface("let same = fun x -> fun y -> x == y; same 1 2");
        assert_ne!(runnable, program);
        let first = runnable.decls.first();
        assert!(
            matches!(first, Some(crate::Decl::Let { name, .. }) if name == "$dict_Eq_Int"),
            "{first:?}"
        );
    }

    #[test]
    fn surface_program_erases_class_declarations() {
        let (_, runnable) = surface("class Describe a where { describe : a -> Int };\n0");
        let has_class = runnable
            .decls
            .iter()
            .any(|decl| matches!(decl, crate::Decl::Class { .. }));
        assert!(!has_class, "{runnable:?}");
        let value = crate::eval_program(&runnable, &crate::Environment::new());
        assert_eq!(value, Ok(crate::Value::Int(0)));
    }

    #[test]
    fn surface_program_erases_instance_only_programs() {
        let src = "data Box a = MkBox a;\ninstance Eq a => Eq (Box a) where { eq = fun x -> fun y -> true };\n0";
        let (_, runnable) = surface(src);
        let has_instance = runnable
            .decls
            .iter()
            .any(|decl| matches!(decl, crate::Decl::Instance { .. }));
        assert!(!has_instance, "{runnable:?}");
        let value = crate::eval_program(&runnable, &crate::Environment::new());
        assert_eq!(value, Ok(crate::Value::Int(0)));
    }

    /// `Box`, `Leq` over `Eq`, and `Leq`/`Eq` instances for `Int` and `Box`;
    /// the `Leq (Box a)` instance uses `eq` under only a `Leq a` given.
    const ORD_DECLS: &str = "data Box a = MkBox a;\n\
        class Eq a => Leq a where { lte : a -> a -> Bool };\n\
        instance Leq Int where { lte = fun x -> fun y -> x <= y };\n\
        instance Eq a => Eq (Box a) where { eq = fun x -> fun y -> (match x with | MkBox p -> (match y with | MkBox q -> eq p q)) };\n\
        instance Leq a => Leq (Box a) where { lte = fun x -> fun y -> (match x with | MkBox p -> (match y with | MkBox q -> if eq p q then true else lte p q)) };\n\
        let unBox = fun b -> (match b with | MkBox v -> v);\n";

    /// A two-step chain: `eq` under only a `Top a` given.
    const TOP_DECLS: &str = "class Leq a => Top a where { top : a -> Int };\n\
        instance Top Int where { top = fun x -> x * 2 };\n\
        instance Top a => Top (Box a) where { top = fun b -> (match b with | MkBox v -> if eq v v then top v + 1 else 0) };\n";

    #[test]
    fn surface_runs_superclass_projection() {
        let src = format!(
            "{ORD_DECLS}(if lte (MkBox 1) (MkBox 2) then 10 else 0) + (if lte (MkBox 3) (MkBox 3) then 1 else 0) + (if lte (MkBox 5) (MkBox 4) then 100 else 0)"
        );
        let (_, runnable) = surface(&src);
        let value = crate::eval_program(&runnable, &crate::Environment::new());
        assert_eq!(value, Ok(crate::Value::Int(11)));
        let chain = format!("{ORD_DECLS}{TOP_DECLS}top (MkBox 5) + top 3");
        let (_, runnable) = surface(&chain);
        let value = crate::eval_program(&runnable, &crate::Environment::new());
        assert_eq!(value, Ok(crate::Value::Int(17)));
    }

    /// `src` type-checked, dictionary-translated and elaborated without the
    /// type-class guard, then checked by Core Lint.
    fn translated_core(src: &str) -> Elaborated {
        let program = prog(src);
        let mut env = TypeEnv::new();
        let typed = typecheck_program_typed_with_env(&program, &mut env).expect("type checks");
        let elab = elaborate_translated(&typed, &env).expect("elaborates");
        let checked = check_elaborated(&elab);
        assert!(checked.is_ok(), "{checked:?}\n{}", elab.term.to_text());
        elab
    }

    /// The Core output of `src` (see `run_core`) without its newline,
    /// checked against the surface output of the erased translation; `src`
    /// must also elaborate and lint without the output wrapper.
    fn class_value(src: &str) -> String {
        translated_core(src);
        let core = run_core(&prog(src)).expect("Core runs");
        let (runnable, shown) = prepare_surface(&prog(src)).expect("surface program");
        let value =
            crate::eval_program(&runnable, &crate::Environment::new()).expect("surface evaluates");
        let printed = crate::output::surface_output(&value, &shown);
        let surface = printed.expect("surface output");
        assert_eq!(core, format!("{surface}\n"), "{src}");
        surface
    }

    #[test]
    fn core_runs_instance_with_context() {
        let src = "data Box a = MkBox a;\ninstance Eq a => Eq (Box a) where { eq = fun x -> fun y -> (match x with | MkBox p -> (match y with | MkBox q -> eq p q)) };\nlet same = fun x -> fun y -> x == y;\n(if same (MkBox 1) (MkBox 2) then 10 else 0) + (if same (MkBox 3) (MkBox 3) then 1 else 0)";
        assert_eq!(class_value(src), "1");
    }

    #[test]
    fn core_runs_context_instance_using_neq() {
        let src = "data Box a = MkBox a;\ninstance Eq a => Eq (Box a) where { eq = fun x -> fun y -> (match x with | MkBox p -> (match y with | MkBox q -> if p != q then false else true)) };\nlet same = fun x -> fun y -> x == y;\n(if same (MkBox 1) (MkBox 2) then 10 else 0) + (if same (MkBox 3) (MkBox 3) then 1 else 0)";
        assert_eq!(class_value(src), "1");
    }

    #[test]
    fn core_runs_self_referencing_instance() {
        let src = "data Nat = Z | S Nat;\ninstance Eq Nat where { eq = fun x -> fun y -> (match x with | Z -> (match y with | Z -> true | S m -> false) | S n -> (match y with | Z -> false | S m -> eq n m)) };\n(if eq (S Z) (S Z) then 10 else 0) + (if eq (S Z) Z then 1 else 0) + (if (S Z) != Z then 100 else 0)";
        assert_eq!(class_value(src), "110");
    }

    #[test]
    fn core_selects_methods_in_class_order() {
        let src = "class Pair a where { first : a -> Int; second : a -> Int };\ninstance Pair Bool where { second = fun b -> 2; first = fun b -> 1 };\nfirst true + second true";
        assert_eq!(class_value(src), "3");
    }

    #[test]
    fn core_instantiates_extra_method_variables() {
        let src = "class Pick a where { pick : a -> b -> b -> b };\ninstance Pick Bool where { pick = fun c -> fun x -> fun y -> if c then x else y };\n(if pick false true false then 10 else 20) + pick true 1 2";
        assert_eq!(class_value(src), "21");
    }

    #[test]
    fn core_selects_extra_variable_method_at_a_type_variable_head() {
        let src = "class Pick a where { pick : a -> b -> b -> b };\ninstance Pick Bool where { pick = fun c -> fun x -> fun y -> if c then x else y };\nlet choose = fun c -> fun x -> fun y -> pick c x y;\nchoose true 1 2 + (if choose false true false then 10 else 20)";
        assert_eq!(class_value(src), "21");
    }

    #[test]
    fn core_runs_constrained_let_over_a_user_class() {
        let src = "class Size a where { size : a -> Int };\ninstance Size Bool where { size = fun b -> if b then 1 else 0 };\nlet twice = fun x -> size x + size x;\ntwice true";
        assert_eq!(class_value(src), "2");
    }

    /// `Option`, `List`, `Functor` and `Monad` with their four instances.
    const MONAD_DECLS: &str = "data Option a = None | Some a;\n\
        data List a = Nil | Cons a (List a);\n\
        class Functor f where { fmap : (a -> b) -> f a -> f b };\n\
        class Monad m where { return : a -> m a; bind : m a -> (a -> m b) -> m b };\n\
        let append = rec app -> fun xs -> fun ys -> (match xs with | Nil -> ys | Cons h t -> Cons h (app t ys));\n\
        let sumList = rec s -> fun xs -> (match xs with | Nil -> 0 | Cons h t -> h + s t);\n\
        let getOr = fun d -> fun o -> (match o with | None -> d | Some v -> v);\n\
        instance Functor Option where { fmap = fun g -> fun o -> (match o with | None -> None | Some v -> Some (g v)) };\n\
        instance Functor List where { fmap = fun g -> fun xs -> (match xs with | Nil -> Nil | Cons h t -> Cons (g h) (fmap g t)) };\n\
        instance Monad Option where { return = fun x -> Some x; bind = fun o -> fun k -> (match o with | None -> None | Some v -> k v) };\n\
        instance Monad List where { return = fun x -> Cons x Nil; bind = fun xs -> fun k -> (match xs with | Nil -> Nil | Cons h t -> append (k h) (bind t k)) };\n";

    #[test]
    fn core_runs_functor_option() {
        let src = format!("{MONAD_DECLS}getOr 0 (fmap (fun x -> x + 1) (Some 41))");
        assert_eq!(class_value(&src), "42");
    }

    #[test]
    fn core_runs_functor_list() {
        let src = format!("{MONAD_DECLS}sumList (fmap (fun x -> x * 10) (Cons 1 (Cons 2 Nil)))");
        assert_eq!(class_value(&src), "30");
    }

    #[test]
    fn core_runs_monad_option() {
        let src = format!(
            "{MONAD_DECLS}getOr 0 (bind (Some 3) (fun x -> return (x + 4))) + getOr 100 (bind None (fun x -> Some x))"
        );
        assert_eq!(class_value(&src), "107");
    }

    #[test]
    fn core_runs_monad_list() {
        let src = format!(
            "{MONAD_DECLS}sumList (bind (Cons 1 (Cons 2 Nil)) (fun x -> Cons x (Cons (x * 10) Nil))) + sumList (return 5)"
        );
        assert_eq!(class_value(&src), "38");
    }

    #[test]
    fn core_runs_user_operators() {
        let src = "let (<+>) = fun x -> fun y -> x * 10 + y;\n1 <+> 2 <+> 3";
        assert_eq!(class_value(src), "123");
    }

    #[test]
    fn core_runs_builtin_operator_values() {
        let src = "let apply = fun f -> f 40 2;\napply (+) + (if (==) 3 3 then 100 else 0) + (if (<) 2 1 then 1000 else 0)";
        assert_eq!(class_value(src), "142");
    }

    #[test]
    fn core_runs_builtin_operator_value_with_eq_constraint() {
        let src =
            "let same = (==);\n(if same 1 1 then 1 else 0) + (if same true false then 10 else 0)";
        assert_eq!(class_value(src), "1");
    }

    #[test]
    fn core_runs_backtick_infix() {
        let src = "let plus = fun x -> fun y -> x + y;\n2 `plus` 3 * 4";
        assert_eq!(class_value(src), "20");
    }

    #[test]
    fn core_runs_an_operator_class_method() {
        let src = "data Option a = None | Some a;\nclass Monad m where { return : a -> m a; (>>=) : m a -> (a -> m b) -> m b };\ninstance Monad Option where { return = fun x -> Some x; (>>=) = fun o -> fun k -> (match o with | None -> None | Some v -> k v) };\nlet getOr = fun d -> fun o -> (match o with | None -> d | Some v -> v);\ngetOr 0 (Some 3 >>= (fun x -> return (x + 4))) + getOr 100 (None >>= (fun x -> Some x))";
        assert_eq!(class_value(src), "107");
    }

    #[test]
    fn core_runs_builtin_sections() {
        let src = "let apply = fun f -> f 10;\napply (+ 1) + apply (100 -) + apply (* 2)";
        assert_eq!(class_value(src), "121");
    }

    #[test]
    fn core_runs_comparison_sections() {
        let src = "(if (< 5) 3 then 1 else 0) + (if (3 ==) 4 then 10 else 0) + (if (>= 2) 2 then 100 else 0)";
        assert_eq!(class_value(src), "101");
    }

    #[test]
    fn core_runs_user_operator_sections() {
        let src = "let (<+>) = fun x -> fun y -> x * 10 + y;\nlet apply = fun f -> f 7;\napply (<+> 1) + apply (2 <+>)";
        assert_eq!(class_value(src), "98");
    }

    #[test]
    fn core_runs_backtick_sections() {
        let src = "let minus = fun x -> fun y -> x - y;\nlet apply = fun f -> f 10;\napply (`minus` 3) + apply (100 `minus`)";
        assert_eq!(class_value(src), "97");
    }

    #[test]
    fn core_runs_sections_with_fmap() {
        let src = format!(
            "{MONAD_DECLS}sumList (fmap (* 10) (Cons 1 (Cons 2 Nil))) + getOr 0 (fmap (100 -) (Some 1))"
        );
        assert_eq!(class_value(&src), "129");
    }

    #[test]
    fn core_runs_eq_section_through_a_dictionary() {
        let src = "let eqTo = fun x -> (x ==);\n(if eqTo true true then 1 else 0) + (if eqTo 2 3 then 10 else 0)";
        assert_eq!(class_value(src), "1");
    }

    #[test]
    fn core_runs_declared_right_associative_operator() {
        let src = "let (<+>) = fun x -> fun y -> x * 10 + y;\ninfixr 5 <+>;\n1 <+> 2 <+> 3";
        assert_eq!(class_value(src), "33");
    }

    #[test]
    fn core_runs_declared_operator_mixed_with_builtins() {
        let src = "let (<+>) = fun x -> fun y -> x * 10 + y;\ninfixl 6 <+>;\n1 + 2 <+> 3 + 4";
        assert_eq!(class_value(src), "37");
    }

    #[test]
    fn core_runs_declared_backtick_fixity() {
        let src = "let minus = fun x -> fun y -> x - y;\ninfixl 6 `minus`;\n10 `minus` 2 * 3";
        assert_eq!(class_value(src), "4");
    }

    #[test]
    fn core_runs_do_option() {
        let src = format!(
            "{MONAD_DECLS}getOr 0 (do {{ x <- Some 3; y <- Some 4; return (x + y) }}) + getOr 100 (do {{ x <- None; return (x + 1) }})"
        );
        assert_eq!(class_value(&src), "107");
    }

    #[test]
    fn core_runs_do_list() {
        let src = format!(
            "{MONAD_DECLS}sumList (do {{ x <- Cons 1 (Cons 2 Nil); y <- Cons 10 (Cons 20 Nil); return (x + y) }})"
        );
        assert_eq!(class_value(&src), "66");
    }

    #[test]
    fn core_runs_do_let_and_bare_statements() {
        let src = format!(
            "{MONAD_DECLS}sumList (do {{ Cons 1 (Cons 2 Nil); let k = 5; return k }}) + getOr 0 (do {{ x <- Some 2; let y : Int = x * 10; return (y + x); }})"
        );
        assert_eq!(class_value(&src), "32");
    }

    #[test]
    fn core_runs_nested_do() {
        let src = format!(
            "{MONAD_DECLS}getOr 0 (do {{ x <- do {{ a <- Some 1; return (a + 1) }}; return (x * 3) }})"
        );
        assert_eq!(class_value(&src), "6");
    }

    #[test]
    fn do_uses_a_user_bind_in_scope() {
        let src = format!(
            "{MONAD_DECLS}getOr 0 (do {{ x <- Some 1; return x }}) + (let bind = fun m -> fun k -> k 100 in do {{ x <- 1; x + 1 }})"
        );
        assert_eq!(class_value(&src), "102");
    }

    #[test]
    fn core_runs_do_in_an_instance_method() {
        let src = format!(
            "{MONAD_DECLS}class Twice m where {{ twice : m Int -> m Int }};\ninstance Twice Option where {{ twice = fun o -> do {{ x <- o; return (x * 2) }} }};\ngetOr 0 (twice (Some 21))"
        );
        assert_eq!(class_value(&src), "42");
    }

    #[test]
    fn do_bind_shadows_an_outer_name() {
        let src = format!(
            "{MONAD_DECLS}let x = 100 in getOr 0 (do {{ x <- Some 1; return (x + 1) }}) + x"
        );
        assert_eq!(class_value(&src), "102");
    }

    #[test]
    fn do_without_bind_in_scope_is_unbound() {
        let result = crate::typechecker::typecheck_program(&prog("do { x <- 1; x }"));
        assert_eq!(
            result.err(),
            Some(crate::typechecker::TypeError::UnboundVariable(
                "bind".to_string()
            ))
        );
    }

    #[test]
    fn core_runs_constrained_let_over_a_constructor_class() {
        let src = format!(
            "{MONAD_DECLS}let incr = fun c -> fmap (fun x -> x + 1) c;\ngetOr 0 (incr (Some 1)) + sumList (incr (Cons 1 (Cons 2 Nil)))"
        );
        assert_eq!(class_value(&src), "7");
    }

    #[test]
    fn core_runs_constructor_class_instance_with_context() {
        let src = format!(
            "{MONAD_DECLS}data Wrap f a = MkWrap (f a);\ninstance Functor f => Functor (Wrap f) where {{ fmap = fun g -> fun w -> (match w with | MkWrap x -> MkWrap (fmap g x)) }};\nlet unwrap = fun w -> (match w with | MkWrap x -> x);\nsumList (unwrap (fmap (fun x -> x + 1) (MkWrap (Cons 1 (Cons 2 Nil)))))"
        );
        assert_eq!(class_value(&src), "5");
    }

    #[test]
    fn residual_monad_body_runs_on_surface_but_not_on_core() {
        let src = format!("{MONAD_DECLS}return 1");
        let (_, runnable) = surface(&src);
        let value = crate::eval_program(&runnable, &crate::Environment::new());
        assert!(value.is_ok(), "{value:?}");
        let core = run_core(&prog(&src));
        assert!(
            core.as_ref().is_err_and(|e| e.starts_with("type error: ")),
            "{core:?}"
        );
        let lint = core_of_program(&prog(&src)).err().unwrap_or_default();
        assert!(
            lint.contains("residual higher-kinded type variable"),
            "{lint}"
        );
    }

    #[test]
    fn core_abstracts_a_residual_body_over_its_dictionary() {
        let elab = translated_core("let same = fun x -> fun y -> x == y; same");
        assert!(matches!(elab.ty, Type::Fun(..)), "{}", elab.ty);
    }

    #[test]
    fn run_core_polymorphic_equality_passes_the_guard() {
        let src = "let same = fun x -> fun y -> x == y;\n(same 3 3, same 'a' 'b')";
        assert_eq!(run_core(&prog(src)), Ok("(true, false)\n".to_string()));
        assert!(dump_lint(&prog(src), false).is_ok());
    }

    #[test]
    fn kernel_check_rejects_a_constrained_function() {
        let src = "let same = fun x -> fun y -> x == y;\n0";
        let err = kernel_check(&prog(src), "same").expect_err("rejected");
        assert!(err.starts_with("rejected: same"), "{err}");
    }

    #[test]
    fn core_runs_superclass_projection_in_a_context_instance() {
        let src = format!(
            "{ORD_DECLS}(if lte (MkBox 1) (MkBox 2) then 10 else 0) + (if lte (MkBox 3) (MkBox 3) then 1 else 0) + (if lte (MkBox 5) (MkBox 4) then 100 else 0)"
        );
        assert_eq!(class_value(&src), "11");
    }

    #[test]
    fn core_runs_constrained_let_over_a_subclass() {
        let src = format!(
            "{ORD_DECLS}let maxOf = fun x -> fun y -> if lte x y then y else x;\nmaxOf 3 7 + unBox (maxOf (MkBox 9) (MkBox 4))"
        );
        assert_eq!(class_value(&src), "16");
    }

    #[test]
    fn core_runs_eq_and_ord_constraints_together() {
        let src = format!(
            "{ORD_DECLS}let le = fun x -> fun y -> if x == y then true else lte x y;\n(if le 2 2 then 1 else 0) + (if le (MkBox 3) (MkBox 1) then 10 else 0) + (if le (MkBox 1) (MkBox 3) then 100 else 0)"
        );
        assert_eq!(class_value(&src), "101");
    }

    #[test]
    fn core_runs_superclass_chain() {
        let src = format!("{ORD_DECLS}{TOP_DECLS}top (MkBox 5) + top 3");
        assert_eq!(class_value(&src), "17");
    }

    /// A polymorphic `maximum` over the built-in `Ord`.
    const MAXIMUM: &str = "let maximum = fun x -> fun y -> if x < y then y else x;\n";

    #[test]
    fn builtin_ord_runs_at_base_types_on_both_evaluators() {
        let ints = format!("{MAXIMUM}maximum 3 7 + maximum 9 4");
        assert_eq!(class_value(&ints), "16");
        let chars = format!("{MAXIMUM}if maximum 'a' 'b' == 'b' then 1 else 0");
        assert_eq!(class_value(&chars), "1");
        let cmp = "match compare 'a' 'b' with | LT -> 1 | EQ -> 2 | GT -> 3";
        assert_eq!(class_value(cmp), "1");
        let floats = "let atMost = fun x -> fun y -> x <= y;\n\
            let atLeast = fun x -> fun y -> x >= y;\n\
            (if atMost 1.5 2.5 then 1 else 0) + (if atLeast 1.5 2.5 then 10 else 0) + (if atMost 2.5 2.5 then 100 else 0)";
        assert_eq!(class_value(floats), "101");
        let both = "let rank = fun x -> fun y -> if x == y then 0 else if x < y then 1 else 2;\n\
            rank 3 3 + rank 1 2 * 10 + rank 'b' 'a' * 100";
        assert_eq!(class_value(both), "210");
    }

    #[test]
    fn builtin_ordering_values_run_without_compare() {
        let from_compare = "data W = W Ordering;\n\
            match W (compare 2 1) with | W o -> (match o with | LT -> 1 | EQ -> 2 | GT -> 3)";
        assert_eq!(class_value(from_compare), "3");
        let from_ctor = "data W = W Ordering;\n\
            match W GT with | W o -> (match o with | LT -> 1 | EQ -> 2 | GT -> 3)";
        assert_eq!(class_value(from_ctor), "3");
        let annotated =
            "let rank = fun (o : Ordering) -> (match o with | LT -> 1 | EQ -> 2 | GT -> 3);\n\
            rank EQ";
        assert_eq!(class_value(annotated), "2");
    }

    /// `Box` with user `Eq` and `Ord` instances; `compare` delegates to `Int`.
    const BOX_ORD: &str = "data Box = MkBox Int;\n\
        instance Eq Box where { eq = fun x -> fun y -> (match x with | MkBox p -> (match y with | MkBox q -> p == q)) };\n\
        instance Ord Box where { compare = fun x -> fun y -> (match x with | MkBox p -> (match y with | MkBox q -> compare p q)) };\n";

    #[test]
    fn user_ord_instance_drives_ordering_operators() {
        let ops = format!(
            "{BOX_ORD}(if MkBox 1 < MkBox 2 then 1 else 0) + (if MkBox 2 <= MkBox 2 then 10 else 0) + (if MkBox 3 > MkBox 4 then 100 else 0) + (if MkBox 3 >= MkBox 4 then 1000 else 0)"
        );
        assert_eq!(class_value(&ops), "11");
        let poly =
            format!("{BOX_ORD}{MAXIMUM}match maximum (MkBox 1) (MkBox 5) with | MkBox v -> v");
        assert_eq!(class_value(&poly), "5");
    }

    /// `Option`, `List`, the `Functor` to `Applicative` to `Monad` chain with
    /// its six instances, and the `append`, `sumList`, `digits` and `getOr`
    /// helpers.
    const CHAIN_DECLS: &str = "data Option a = None | Some a;\n\
        data List a = Nil | Cons a (List a);\n\
        class Functor f where { map : (a -> b) -> f a -> f b };\n\
        class Functor f => Applicative f where { pure : a -> f a; ap : f (a -> b) -> f a -> f b };\n\
        class Applicative m => Monad m where { bind : m a -> (a -> m b) -> m b };\n\
        let append = rec app -> fun xs -> fun ys -> (match xs with | Nil -> ys | Cons h t -> Cons h (app t ys));\n\
        let sumList = rec s -> fun xs -> (match xs with | Nil -> 0 | Cons h t -> h + s t);\n\
        let digits = rec d -> fun acc -> fun xs -> (match xs with | Nil -> acc | Cons h t -> d (acc * 10 + h) t);\n\
        let getOr = fun d -> fun o -> (match o with | None -> d | Some v -> v);\n\
        instance Functor Option where { map = fun g -> fun o -> (match o with | None -> None | Some v -> Some (g v)) };\n\
        instance Functor List where { map = fun g -> fun xs -> (match xs with | Nil -> Nil | Cons h t -> Cons (g h) (map g t)) };\n\
        instance Applicative Option where { pure = fun x -> Some x; ap = fun mf -> fun mx -> (match mf with | None -> None | Some g -> map g mx) };\n\
        instance Applicative List where { pure = fun x -> Cons x Nil; ap = fun fs -> fun xs -> (match fs with | Nil -> Nil | Cons g rest -> append (map g xs) (ap rest xs)) };\n\
        instance Monad Option where { bind = fun o -> fun k -> (match o with | None -> None | Some v -> k v) };\n\
        instance Monad List where { bind = fun xs -> fun k -> (match xs with | Nil -> Nil | Cons h t -> append (k h) (bind t k)) };\n";

    /// `Wrap f` with `Functor`, `Applicative` and `Monad` instances under
    /// contexts: each superclass field comes from the context one hop up, and
    /// `bind` uses `map` on `f`, two hops up from `Monad f`.
    const WRAP_DECLS: &str = "data Wrap f a = MkWrap (f a);\n\
        instance Functor f => Functor (Wrap f) where { map = fun g -> fun w -> (match w with | MkWrap x -> MkWrap (map g x)) };\n\
        instance Applicative f => Applicative (Wrap f) where { pure = fun x -> MkWrap (pure x); ap = fun wg -> fun wx -> (match wg with | MkWrap fg -> (match wx with | MkWrap fx -> MkWrap (ap fg fx))) };\n\
        instance Monad f => Monad (Wrap f) where { bind = fun w -> fun k -> (match w with | MkWrap x -> MkWrap (bind (map k x) (fun r -> (match r with | MkWrap y -> y)))) };\n\
        let unwrap = fun w -> (match w with | MkWrap x -> x);\n";

    #[test]
    fn core_runs_chain_do_with_pure() {
        let src = format!(
            "{CHAIN_DECLS}getOr 0 (do {{ x <- Some 3; y <- Some 4; pure (x + y) }}) + getOr 100 (do {{ x <- None; pure (x + 1) }}) + sumList (do {{ x <- Cons 1 (Cons 2 Nil); y <- Cons 10 (Cons 20 Nil); pure (x + y) }})"
        );
        assert_eq!(class_value(&src), "173");
    }

    #[test]
    fn core_runs_chain_ap_in_order() {
        let src = format!(
            "{CHAIN_DECLS}digits 0 (ap (Cons (fun x -> x + 1) (Cons (fun x -> x * 2) Nil)) (Cons 1 (Cons 3 Nil))) + getOr 0 (ap (Some (fun x -> x * 2)) (Some 21)) * 10000"
        );
        assert_eq!(class_value(&src), "422426");
    }

    #[test]
    fn core_runs_a_function_over_the_chain() {
        let src = format!(
            "{CHAIN_DECLS}let pairUp = fun m -> fun n -> bind m (fun x -> bind n (fun y -> pure (x * 10 + y)));\ngetOr 0 (pairUp (Some 1) (Some 2)) + sumList (pairUp (Cons 1 (Cons 2 Nil)) (Cons 3 Nil))"
        );
        assert_eq!(class_value(&src), "48");
    }

    #[test]
    fn core_runs_chain_instances_with_contexts() {
        let src = format!(
            "{CHAIN_DECLS}{WRAP_DECLS}getOr 0 (unwrap (do {{ x <- MkWrap (Some 3); y <- pure 4; pure (x * y) }})) + sumList (unwrap (bind (MkWrap (Cons 1 (Cons 2 Nil))) (fun x -> MkWrap (Cons x (Cons (x * 10) Nil)))))"
        );
        assert_eq!(class_value(&src), "45");
    }

    #[test]
    fn core_runs_map_and_ap_through_context_instances() {
        let src = format!(
            "{CHAIN_DECLS}{WRAP_DECLS}sumList (unwrap (ap (pure (fun x -> x + 1)) (map (fun x -> x * 2) (MkWrap (Cons 1 (Cons 2 Nil))))))"
        );
        assert_eq!(class_value(&src), "8");
    }

    #[test]
    fn core_runs_constrained_operator_lets_over_the_chain() {
        let src = format!(
            "{CHAIN_DECLS}infixl 1 >>=;\ninfixl 4 <$>, <*>;\nlet (>>=) = fun m -> fun k -> bind m k;\nlet (<$>) = fun g -> fun x -> map g x;\nlet (<*>) = fun mf -> fun mx -> ap mf mx;\ngetOr 0 ((fun x -> x * 10) <$> Some 2 >>= (fun y -> Some (y + 1))) + sumList ((fun x -> fun y -> x + y) <$> Cons 1 (Cons 2 Nil) <*> Cons 10 Nil)"
        );
        assert_eq!(class_value(&src), "44");
    }

    #[test]
    fn applicative_instance_needs_an_earlier_functor_instance() {
        let classes = "data Option a = None | Some a;\nclass Functor f where { map : (a -> b) -> f a -> f b };\nclass Functor f => Applicative f where { pure : a -> f a; ap : f (a -> b) -> f a -> f b };\n";
        let applicative = "instance Applicative Option where { pure = fun x -> Some x; ap = fun mf -> fun mx -> None };\n";
        let functor = "instance Functor Option where { map = fun g -> fun o -> None };\n";
        for src in [
            format!("{classes}{applicative}0"),
            format!("{classes}{applicative}{functor}0"),
        ] {
            let result = crate::typechecker::typecheck_program(&prog(&src));
            assert!(
                matches!(&result, Err(crate::typechecker::TypeError::NoInstance(text)) if text.starts_with("Functor")),
                "{result:?}"
            );
        }
    }
}
