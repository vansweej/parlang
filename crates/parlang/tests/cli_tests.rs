use std::env;
/// CLI integration tests
/// These tests verify the command-line interface functionality
use std::fs;
use std::process::{Command, Stdio};

#[test]
fn test_cli_file_execution() {
    // Create a temporary test file
    let test_file = env::temp_dir().join("test_program.par");
    fs::write(&test_file, "1 + 2 + 3").unwrap();

    // Execute the file with the CLI
    let output = Command::new("cargo")
        .args(["run", "--quiet", "--", test_file.to_str().unwrap()])
        .output()
        .expect("Failed to execute command");

    // Clean up
    let _ = fs::remove_file(&test_file);

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim(), "6");
}

#[test]
fn test_repl_eof_exits_successfully() {
    let output = Command::new("cargo")
        .args(["run", "--quiet", "--"])
        .stdin(Stdio::null())
        .output()
        .expect("Failed to execute command");

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Goodbye!"), "stdout was: {stdout}");
}

#[test]
fn test_cli_rejects_an_oversized_file() {
    let path = env::temp_dir().join(format!("parlang-{}-oversized.par", std::process::id()));
    fs::File::create(&path)
        .unwrap()
        .set_len(parlang::modules::MAX_MODULE_BYTES + 1)
        .unwrap();
    let output = Command::new("cargo")
        .args(["run", "--quiet", "--"])
        .arg(&path)
        .output()
        .expect("Failed to execute command");
    let _ = fs::remove_file(&path);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Failed to read file"),
        "stderr was: {stderr}"
    );
    assert!(stderr.contains("size limit"), "stderr was: {stderr}");
}

#[test]
fn calibration_nesting_at_the_parser_limit_runs() {
    let parens = parlang::depth::MAX_PARSE_NESTING - 1;
    let source = format!("{}1{}", "(".repeat(parens), ")".repeat(parens));
    for args in [&[][..], &["--core"][..]] {
        let output = run_cli_on_source("calib-nesting", &source, args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {stderr}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "1");
    }
}

#[test]
fn calibration_long_string_literal_runs() {
    // Bound, not printed: this calibrates the static passes; printing is covered by long_string_result_prints_on_both_evaluators.
    let source = format!("let s = \"{}\" in 1", "a".repeat(3_000));
    for args in [&[][..], &["--core"][..]] {
        let output = run_cli_on_source("calib-string", &source, args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {stderr}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "1");
    }
}

#[test]
fn string_literal_past_the_eval_depth_limit_runs() {
    let source = format!("let s = \"{}\" in 1", "a".repeat(5_000));
    for args in [&[][..], &["--core"][..]] {
        let output = run_cli_on_source("long-string", &source, args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {stderr}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "1");
    }
}

#[test]
fn long_string_result_prints_on_both_evaluators() {
    let text = "a".repeat(5_000);
    let source = format!("\"{text}\"");
    for args in [&[][..], &["--core"][..]] {
        let output = run_cli_on_source("long-string-show", &source, args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {stderr}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout.trim(), format!("\"{text}\""), "{args:?}");
    }
}

#[test]
fn calibration_deep_infix_chain_never_aborts() {
    let terms = parlang::depth::MAX_AST_DEPTH - 10;
    let source = format!("1{}", " + 1".repeat(terms - 1));
    let modes: [&[&str]; 3] = [&[], &["--core"], &["--dump", "--stage", "lint"]];
    for args in modes {
        let output = run_cli_on_source("calib-chain", &source, args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.code().is_some(),
            "{args:?} died by signal: {stderr}"
        );
    }
}

#[test]
fn calibration_chain_past_the_depth_limit_is_a_clean_error() {
    let terms = parlang::depth::MAX_AST_DEPTH + 1;
    let source = format!("1{}", " + 1".repeat(terms - 1));
    let output = run_cli_on_source("calib-too-deep", &source, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr was: {stderr}");
    assert!(
        stderr.contains("expression depth limit of 10000 exceeded"),
        "stderr was: {stderr}"
    );
}

/// Near-cap deep pattern and arrow-type programs: 900 levels plus at most
/// three enclosing `let`, `fun` and `match` levels stay under the limit.
fn near_cap_front_end_programs() -> [(&'static str, String); 2] {
    let depth = 900;
    let pattern = format!("{}x{}", "{ a: ".repeat(depth), " }".repeat(depth));
    let arrows = format!("{}Int", "Int -> ".repeat(depth));
    let pattern_program = format!("let f = fun r -> match r with | {pattern} -> x in 0");
    let arrow_program = format!("let f = fun (x : {arrows}) -> 1 in 2");
    [
        ("calib-pattern", pattern_program),
        ("calib-arrows", arrow_program),
    ]
}

#[test]
fn calibration_deep_patterns_and_types_never_abort() {
    let modes: [&[&str]; 2] = [&[], &["--core"]];
    for (tag, source) in near_cap_front_end_programs() {
        for args in modes {
            let output = run_cli_on_source(tag, &source, args);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.code().is_some(),
                "{tag} {args:?} died by signal: {stderr}"
            );
            assert!(!stderr.contains("Parse error"), "{tag} {args:?}: {stderr}");
        }
    }
}

#[test]
fn calibration_arrow_chain_past_the_nesting_limit_is_a_clean_error() {
    let count = parlang::depth::MAX_PARSE_NESTING + 1;
    let arrows = format!("{}Int", "Int -> ".repeat(count));
    let source = format!("let f = fun (x : {arrows}) -> 1 in 2");
    let output = run_cli_on_source("calib-arrows-too-deep", &source, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr was: {stderr}");
    assert!(
        stderr.contains("Parse error: nesting depth limit of 1000 exceeded"),
        "stderr was: {stderr}"
    );
    assert_eq!(
        stderr.matches("Parse error").count(),
        1,
        "stderr was: {stderr}"
    );
}

#[test]
fn test_cli_file_not_found() {
    // Try to execute a non-existent file
    let nonexistent = env::temp_dir().join("nonexistent_file.par");
    let output = Command::new("cargo")
        .args(["run", "--quiet", "--", nonexistent.to_str().unwrap()])
        .output()
        .expect("Failed to execute command");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Failed to read file"));
}

#[test]
fn test_cli_parse_error() {
    // Create a temporary test file with invalid syntax
    let test_file = env::temp_dir().join("test_parse_error.par");
    fs::write(&test_file, "let x = in y").unwrap();

    let output = Command::new("cargo")
        .args(["run", "--quiet", "--", test_file.to_str().unwrap()])
        .output()
        .expect("Failed to execute command");

    // Clean up
    let _ = fs::remove_file(&test_file);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Parse error"));
    assert_eq!(stderr.matches("Parse error:").count(), 1, "{stderr}");
}

#[test]
fn test_cli_eval_error() {
    // Create a temporary test file with runtime error
    let test_file = env::temp_dir().join("test_eval_error.par");
    fs::write(&test_file, "1 / 0").unwrap();

    let output = Command::new("cargo")
        .args(["run", "--quiet", "--", test_file.to_str().unwrap()])
        .output()
        .expect("Failed to execute command");

    // Clean up
    let _ = fs::remove_file(&test_file);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Error") || stderr.contains("Division by zero"));
}

#[test]
fn test_cli_dump_text() {
    let test_file = env::temp_dir().join("test_dump_text.par");
    fs::write(&test_file, "1 + 2").unwrap();

    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            test_file.to_str().unwrap(),
            "--dump",
        ])
        .output()
        .expect("Failed to execute command");

    let _ = fs::remove_file(&test_file);

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("(1 + 2)"), "stdout was: {stdout}");
}

#[test]
fn test_cli_dump_dot() {
    let test_file = env::temp_dir().join("test_dump_dot.par");
    fs::write(&test_file, "1 + 2").unwrap();

    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            test_file.to_str().unwrap(),
            "--dump-dot",
        ])
        .output()
        .expect("Failed to execute command");

    let _ = fs::remove_file(&test_file);

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("digraph AST"), "stdout was: {stdout}");
}

#[test]
fn test_cli_dump_requires_file() {
    let output = Command::new("cargo")
        .args(["run", "--quiet", "--", "--dump"])
        .output()
        .expect("Failed to execute command");

    assert!(!output.status.success());
}

#[test]
fn test_cli_dump_stage_typed_text() {
    let test_file = env::temp_dir().join("test_stage_typed_text.par");
    fs::write(&test_file, "(fun x -> x) 100").unwrap();
    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            test_file.to_str().unwrap(),
            "--dump",
            "--stage",
            "typed",
        ])
        .output()
        .expect("Failed to execute command");
    let _ = fs::remove_file(&test_file);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("func: Fun x : Int -> Int"),
        "stdout was: {stdout}"
    );
}

#[test]
fn test_cli_dump_stage_typed_dot() {
    let test_file = env::temp_dir().join("test_stage_typed_dot.par");
    fs::write(&test_file, "1 + 2").unwrap();
    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            test_file.to_str().unwrap(),
            "--dump-dot",
            "--stage",
            "typed",
        ])
        .output()
        .expect("Failed to execute command");
    let _ = fs::remove_file(&test_file);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("digraph TypedAST"), "stdout was: {stdout}");
}

#[test]
fn test_cli_dump_stage_parsed_explicit() {
    let test_file = env::temp_dir().join("test_stage_parsed.par");
    fs::write(&test_file, "1 + 2").unwrap();
    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            test_file.to_str().unwrap(),
            "--dump",
            "--stage",
            "parsed",
        ])
        .output()
        .expect("Failed to execute command");
    let _ = fs::remove_file(&test_file);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("(1 + 2)"), "stdout was: {stdout}");
}

#[test]
fn test_cli_stage_requires_dump() {
    let test_file = env::temp_dir().join("test_stage_requires.par");
    fs::write(&test_file, "1 + 2").unwrap();
    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            test_file.to_str().unwrap(),
            "--stage",
            "typed",
        ])
        .output()
        .expect("Failed to execute command");
    let _ = fs::remove_file(&test_file);
    assert!(!output.status.success());
}

#[test]
fn test_cli_dump_stage_typed_type_error() {
    let test_file = env::temp_dir().join("test_stage_type_error.par");
    fs::write(&test_file, "1 + true").unwrap();
    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            test_file.to_str().unwrap(),
            "--dump",
            "--stage",
            "typed",
        ])
        .output()
        .expect("Failed to execute command");
    let _ = fs::remove_file(&test_file);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("type error"), "stderr was: {stderr}");
}

#[test]
fn test_cli_complex_program() {
    // Test a more complex program
    let test_file = env::temp_dir().join("test_complex.par");
    let program = r"
        let factorial = rec f -> fun n ->
            if n == 0
            then 1
            else n * f (n - 1)
        in factorial 5
    ";
    fs::write(&test_file, program).unwrap();

    let output = Command::new("cargo")
        .args(["run", "--quiet", "--", test_file.to_str().unwrap()])
        .output()
        .expect("Failed to execute command");

    // Clean up
    let _ = fs::remove_file(&test_file);

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim(), "120");
}

#[test]
fn test_cli_multiline_program() {
    // Test a multiline program
    let test_file = env::temp_dir().join("test_multiline.par");
    let program = r"
let x = 10 in
let y = 20 in
let z = 30 in
x + y + z
    ";
    fs::write(&test_file, program).unwrap();

    let output = Command::new("cargo")
        .args(["run", "--quiet", "--", test_file.to_str().unwrap()])
        .output()
        .expect("Failed to execute command");

    // Clean up
    let _ = fs::remove_file(&test_file);

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim(), "60");
}

#[test]
fn test_cli_core_arithmetic() {
    let test_file = env::temp_dir().join("test_core_arith.par");
    fs::write(&test_file, "1 + 2 * 3").unwrap();

    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            test_file.to_str().unwrap(),
            "--core",
        ])
        .output()
        .expect("Failed to execute command");

    let _ = fs::remove_file(&test_file);

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim(), "7");
}

#[test]
fn test_cli_core_tuple() {
    let test_file = env::temp_dir().join("test_core_tuple.par");
    fs::write(&test_file, "let id = fun x -> x in (id 1, id true)").unwrap();

    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            test_file.to_str().unwrap(),
            "--core",
        ])
        .output()
        .expect("Failed to execute command");

    let _ = fs::remove_file(&test_file);

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim(), "(1, true)");
}

#[test]
fn test_cli_dump_stage_lint() {
    let test_file = env::temp_dir().join("test_dump_stage_lint.par");
    fs::write(&test_file, "1 + 2").unwrap();

    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            test_file.to_str().unwrap(),
            "--dump",
            "--stage",
            "lint",
        ])
        .output()
        .expect("Failed to execute command");

    let _ = fs::remove_file(&test_file);

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim(), "lint ok: Int");
}

#[test]
fn test_cli_core_conflicts_with_dump() {
    let test_file = env::temp_dir().join("test_core_conflicts_with_dump.par");
    fs::write(&test_file, "1 + 2").unwrap();

    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            test_file.to_str().unwrap(),
            "--core",
            "--dump",
        ])
        .output()
        .expect("Failed to execute command");

    let _ = fs::remove_file(&test_file);

    assert!(!output.status.success());
}

#[test]
fn test_cli_trace() {
    let test_file = env::temp_dir().join("test_cli_trace.par");
    fs::write(&test_file, "1 + 2 * 3").unwrap();

    let output = Command::new("cargo")
        .args(["run", "--quiet", "--", "trace", test_file.to_str().unwrap()])
        .output()
        .expect("Failed to execute command");

    let _ = fs::remove_file(&test_file);

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.is_empty()).collect();
    assert!(lines[0].starts_with("0: "), "lines were: {lines:?}");
    assert!(
        lines.iter().any(|l| l.starts_with("1: ")),
        "lines were: {lines:?}"
    );
    let last = *lines.last().expect("non-empty trace");
    assert_eq!(last, "result: 7");
    assert!(
        lines[..lines.len() - 1].iter().any(|l| l.contains('7')),
        "lines were: {lines:?}"
    );
}

/// The trace preflight fails before streaming: with one unit of fuel too
/// few for `1 + 2`, neither view prints a single step on stdout.
#[test]
fn test_cli_trace_step_limit_prints_nothing() {
    let test_file = env::temp_dir().join("test_cli_trace_step_limit_prints_nothing.par");
    fs::write(&test_file, "1 + 2").unwrap();
    for raw in [false, true] {
        let mut args = vec!["run", "--quiet", "--", "trace", test_file.to_str().unwrap()];
        if raw {
            args.push("--raw");
        }
        args.extend(["--fuel", "5"]);
        let output = Command::new("cargo")
            .args(&args)
            .output()
            .expect("Failed to execute command");
        assert!(!output.status.success());
        assert!(output.stdout.is_empty(), "stdout was: {:?}", output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("trace error: step limit of 5 exceeded"),
            "stderr was: {stderr}"
        );
    }
    let _ = fs::remove_file(&test_file);
}

#[test]
fn test_cli_trace_step_limit() {
    let test_file = env::temp_dir().join("test_cli_trace_step_limit.par");
    fs::write(&test_file, "1 + 2 * 3").unwrap();

    let output = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            "trace",
            test_file.to_str().unwrap(),
            "--fuel",
            "1",
        ])
        .output()
        .expect("Failed to execute command");

    let _ = fs::remove_file(&test_file);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("step limit"), "stderr was: {stderr}");
}

#[test]
fn test_cli_deeply_nested_input_runs_on_the_evaluator_stack() {
    let source = nested_additions(999);
    let cases = [
        ("deep_surface", &[][..], "1000"),
        ("deep_core", &["--core"][..], "1000"),
        (
            "deep_lint",
            &["--dump", "--stage", "lint"][..],
            "lint ok: Int",
        ),
    ];
    for (tag, args, expected) in cases {
        let output = run_cli_on_source(tag, &source, args);
        assert!(
            output.status.success(),
            "{tag}: stderr was: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout.trim(), expected, "{tag}");
    }
}

/// Writes `source` to a pid-unique temp file tagged `tag`, runs the CLI with
/// `args` followed by that path, then removes the file.
fn run_cli_on_source(tag: &str, source: &str, args: &[&str]) -> std::process::Output {
    let name = format!("parlang_cli_{}_{tag}.par", std::process::id());
    let test_file = env::temp_dir().join(name);
    fs::write(&test_file, source).unwrap();
    let output = Command::new("cargo")
        .args(["run", "--quiet", "--"])
        .args(args)
        .arg(&test_file)
        .output()
        .expect("Failed to execute command");
    let _ = fs::remove_file(&test_file);
    output
}

/// `count` right-nested additions of `1`, which evaluate to `count + 1`.
fn nested_additions(count: usize) -> String {
    format!("{}1{}", "(1 + ".repeat(count), ")".repeat(count))
}

#[test]
fn test_cli_undeclared_payload_type_variable_is_rejected_on_both_evaluators() {
    let source = "data T = A a;\n0";
    for args in [&[][..], &["--core"][..]] {
        let output = run_cli_on_source("undeclared_tyvar", source, args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{args:?}: {stderr}");
        assert!(
            stderr.contains("Undeclared type variable a in data declaration T"),
            "{args:?}: {stderr}"
        );
    }
}

#[test]
fn test_cli_core_fuel_stops_a_divergent_program() {
    let source = "let spin = rec f -> fun n -> if n < 0 then 0 else f (n + 1);\nspin 0";
    let output = run_cli_on_source("core_fuel", source, &["--core", "--fuel", "1000"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("step limit"), "stderr was: {stderr}");
}

#[test]
fn test_cli_surface_fuel_stops_a_divergent_program() {
    let source = "let spin = rec f -> fun n -> if n < 0 then 0 else f (n + 1);\nspin 0";
    let output = run_cli_on_source("surface_fuel", source, &["--fuel", "1000"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("step limit"), "stderr was: {stderr}");
}

#[test]
fn test_cli_kernel_check() {
    let test_file = env::temp_dir().join("test_cli_kernel_check.par");
    fs::write(&test_file, "let inc = fun x -> x + 1;\n0").unwrap();
    let path = test_file.to_str().unwrap();
    let ok = Command::new("cargo")
        .args(["run", "--quiet", "--", "kernel-check", path, "--fn", "inc"])
        .output()
        .expect("Failed to execute command");
    let _ = fs::remove_file(&test_file);
    assert!(ok.status.success());
    let stdout = String::from_utf8_lossy(&ok.stdout);
    assert_eq!(stdout.trim(), "eligible: inc");

    let factorial = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/factorial.par");
    let bad = Command::new("cargo")
        .args([
            "run",
            "--quiet",
            "--",
            "kernel-check",
            factorial,
            "--fn",
            "factorial",
        ])
        .output()
        .expect("Failed to execute command");
    assert!(!bad.status.success());
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(stderr.contains("R3 recursion"), "stderr was: {stderr}");
}
