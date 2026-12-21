use std::io::Write;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Run a `ParLang` `.par` file through parse + eval and print the resulting value.
#[derive(Parser)]
#[command(name = "parlang-driver")]
#[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
#[command(group(clap::ArgGroup::new("dump_mode").args(["dump", "dump_dot"])))]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// Path to the `.par` source file to evaluate.
    #[arg(required = true)]
    path: Option<std::path::PathBuf>,

    /// Dump the AST as text IR to stdout, then exit (skips evaluation).
    #[arg(long, conflicts_with = "dump_dot")]
    dump: bool,

    /// Dump the AST as Graphviz DOT to stdout, then exit (skips evaluation).
    #[arg(long)]
    dump_dot: bool,

    /// Pipeline stage to dump: `parsed` (default), `typed`, `core` or `lint` (requires --dump or --dump-dot).
    #[arg(long, value_enum, requires = "dump_mode")]
    stage: Option<Stage>,

    /// Evaluate the program on the Core CEK machine instead of the surface evaluator.
    #[arg(long, conflicts_with = "dump_mode")]
    core: bool,

    /// Stop evaluation after N steps; unlimited when omitted.
    #[arg(long, value_name = "N", conflicts_with = "dump_mode")]
    fuel: Option<usize>,
}

#[derive(Subcommand)]
enum Commands {
    /// Trace a program's evaluation on the Core CEK machine.
    Trace {
        /// Path to the `.par` source file to trace.
        path: std::path::PathBuf,
        /// Maximum number of machine steps before giving up.
        #[arg(long, default_value_t = 10_000)]
        fuel: usize,
        /// Print every raw machine step instead of the reduction view.
        #[arg(long)]
        raw: bool,
    },
}

/// Which pipeline stage to dump.
#[derive(Copy, Clone, clap::ValueEnum)]
enum Stage {
    /// The AST straight from the parser.
    Parsed,
    /// The type-annotated AST after Hindley-Milner inference.
    Typed,
    /// The elaborated Core term (elaboration only, no Core lint).
    Core,
    /// The elaborated Core term checked by Core lint.
    Lint,
}

/// Dump the loaded program at the chosen `stage`, as DOT when `dot` is set.
///
/// Runs `typecheck_program_typed` for the `typed` stage; a type error prints
/// `type error: <e>` to stderr and returns a failing `ExitCode`. Renamed
/// names in the dump and in errors are demangled.
fn run_dump(loaded: &Loaded, stage: Stage, dot: bool) -> ExitCode {
    let program = loaded.program();
    let outcome = match stage {
        Stage::Parsed => Ok(if dot {
            format!("{}\n", parlang::program_to_dot(program))
        } else {
            format!("{program}\n")
        }),
        Stage::Typed => parlang::typecheck_program_typed(program)
            .map_err(|e| format!("type error: {e}"))
            .map(|typed| {
                if dot {
                    format!("{}\n", parlang::typed_program_to_dot(&typed))
                } else {
                    parlang::typed_program_to_text(&typed)
                }
            }),
        Stage::Core => parlang::pipeline::dump_core(program, dot),
        Stage::Lint => parlang::pipeline::dump_lint(program, dot),
    };
    print_outcome(loaded.demangle_outcome(outcome))
}

/// Print a pipeline `outcome`: `Ok` text to stdout, `Err` message to stderr with a failing code.
fn print_outcome(outcome: Result<String, String>) -> ExitCode {
    match outcome {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// A loaded program: parsed as is, or linked with its imports.
enum Loaded {
    /// A file without imports, exactly as parsed.
    Plain(parlang::Program),
    /// A file linked with its imports and the implicit prelude.
    Linked(parlang::modules::Linked),
}

impl Loaded {
    /// The program to run.
    fn program(&self) -> &parlang::Program {
        match self {
            Self::Plain(program) => program,
            Self::Linked(linked) => &linked.program,
        }
    }

    /// `text` with renamed names shown in their source spelling.
    fn demangle(&self, text: &str) -> String {
        match self {
            Self::Plain(_) => text.to_string(),
            Self::Linked(linked) => linked.demangle(text),
        }
    }

    /// `outcome` with both its text and its error demangled, for dumps (never
    /// for a program's result value, nor a trace's `result:` line).
    fn demangle_outcome(&self, outcome: Result<String, String>) -> Result<String, String> {
        outcome
            .map(|text| self.demangle(&text))
            .map_err(|text| self.demangle(&text))
    }
}

/// Read and parse the `.par` file at `path`, linking its imports (a file
/// without imports parses exactly as before), returning the user-facing
/// error on failure.
fn load_program(path: &std::path::Path) -> Result<Loaded, String> {
    let source = parlang::modules::read_source_file(path)
        .map_err(|err| format!("error: cannot read {}: {err}", path.display()))?;
    if let Some(linked) = parlang::pipeline::link_file_imports(path, &source)? {
        return Ok(Loaded::Linked(linked));
    }
    parlang::parse_program(&source).map(Loaded::Plain)
}

/// Streams the trace of `loaded` to a locked, buffered stdout via `stream_trace_into`.
fn stream_trace(loaded: &Loaded, fuel: usize, raw: bool) -> Result<String, String> {
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    stream_trace_into(loaded, fuel, raw, &mut out)
}

/// Streams the trace of `loaded` to `out`: step entries demangled, the
/// `result:` line verbatim, then flushes `out`. A failing trace writes
/// nothing. Any write or flush error becomes `error: failed to write trace`.
/// Returns an empty string, so `print_outcome` adds nothing on success.
fn stream_trace_into(
    loaded: &Loaded,
    fuel: usize,
    raw: bool,
    out: &mut dyn Write,
) -> Result<String, String> {
    let mut failure: Option<std::io::Error> = None;
    let result = parlang::pipeline::trace_core_to(loaded.program(), fuel, raw, &mut |entry| {
        if failure.is_none() {
            failure = out.write_all(loaded.demangle(entry).as_bytes()).err();
        }
    })?;
    if let Some(error) = failure {
        return Err(format!("error: failed to write trace: {error}"));
    }
    out.write_all(result.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|error| format!("error: failed to write trace: {error}"))?;
    Ok(String::new())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // Every front-end pass recurses on the input's nesting depth, so the
    // whole run gets the evaluator stack instead of the 8 MiB main thread.
    stack_exit_code(parlang::run_on_evaluator_stack(move || run_cli(&cli)))
}

/// The process exit code for a driver run on the evaluator stack: the run's
/// own code, or `error: <e>` on stderr and failure when the evaluator worker
/// could not be spawned or panicked.
fn stack_exit_code(result: Result<ExitCode, parlang::EvaluatorStackError>) -> ExitCode {
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Runs the driver for the parsed `cli`: trace, load, dump, Core or surface
/// evaluation. Called on the evaluator stack by `main`; prints its own output
/// and returns the process exit code.
fn run_cli(cli: &Cli) -> ExitCode {
    if let Some(Commands::Trace { path, fuel, raw }) = &cli.command {
        return print_outcome(load_program(path).and_then(|loaded| {
            stream_trace(&loaded, *fuel, *raw).map_err(|text| loaded.demangle(&text))
        }));
    }

    // Clap's `required = true` on `path` (negated only by a subcommand) rejects
    // a missing path at parse time, but a `Cli` built directly can still lack
    // one, so report it instead of panicking.
    let Some(path) = cli.path.as_deref() else {
        eprintln!("error: missing <PATH>");
        return ExitCode::FAILURE;
    };

    let loaded = match load_program(path) {
        Ok(loaded) => loaded,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };

    if cli.dump || cli.dump_dot {
        let stage = cli.stage.unwrap_or(Stage::Parsed);
        return run_dump(&loaded, stage, cli.dump_dot);
    }

    if cli.core {
        // The result value is printed as computed; only errors are demangled.
        let outcome = parlang::pipeline::run_core_with_fuel(loaded.program(), cli.fuel);
        return print_outcome(outcome.map_err(|message| loaded.demangle(&message)));
    }

    let (program, shown) = match parlang::pipeline::prepare_surface(loaded.program()) {
        Ok(prepared) => prepared,
        Err(message) => {
            eprintln!("{}", loaded.demangle(&message));
            return ExitCode::FAILURE;
        }
    };

    let fuel = cli.fuel;
    let result = parlang::run_on_evaluator_stack(move || {
        let env = parlang::Environment::new();
        let value = parlang::eval_program_with_fuel(&program, &env, fuel)
            .map_err(|error| format!("eval error: {error}"))?;
        parlang::output::surface_output(&value, &shown)
            .map_err(|error| format!("eval error: {error}"))
    });
    report_surface(&loaded, result)
}

/// Prints a surface evaluation `result` for `loaded`: the value text to
/// stdout, an evaluation error demangled to stderr, or an evaluator-stack
/// failure as `eval error: <e>`; returns the matching exit code.
fn report_surface(
    loaded: &Loaded,
    result: Result<Result<String, String>, parlang::EvaluatorStackError>,
) -> ExitCode {
    match result {
        Ok(Ok(text)) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Ok(Err(error)) => {
            eprintln!("{}", loaded.demangle(&error));
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("eval error: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Absolute path of the driver fixture `name`.
    fn fixture(name: &str) -> String {
        format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
    }

    /// Whether `code` is `ExitCode::SUCCESS` (`ExitCode` is compared by its debug text).
    fn is_success(code: ExitCode) -> bool {
        format!("{code:?}") == format!("{:?}", ExitCode::SUCCESS)
    }

    /// Parses `args` as driver arguments and runs `run_cli` in-process.
    fn run_args(args: &[&str]) -> ExitCode {
        let mut full_args = vec!["parlang-driver"];
        full_args.extend_from_slice(args);
        let cli = Cli::try_parse_from(full_args).expect("valid driver arguments");
        run_cli(&cli)
    }

    /// Writes `source` to a pid-unique temp file tagged `tag`, runs the driver
    /// in-process with `flags` followed by that path, then removes the file.
    fn run_on_source(tag: &str, source: &str, flags: &[&str]) -> ExitCode {
        let name = format!("parlang_driver_unit_{}_{tag}.par", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, source).expect("write temp program");
        let path_text = path.to_str().expect("temp path is utf-8").to_string();
        let mut args: Vec<&str> = flags.to_vec();
        args.push(path_text.as_str());
        let code = run_args(&args);
        let _ = std::fs::remove_file(&path);
        code
    }

    /// A writer that rejects every flush, and every write when `reject_writes` is set.
    struct BrokenSink {
        reject_writes: bool,
    }

    impl Write for BrokenSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.reject_writes {
                Err(std::io::Error::other("sink rejected write"))
            } else {
                Ok(buf.len())
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::other("sink rejected flush"))
        }
    }

    /// The `let_binding.par` fixture, loaded.
    fn let_binding() -> Loaded {
        let path = fixture("let_binding.par");
        let loaded = load_program(std::path::Path::new(&path));
        loaded.expect("fixture loads")
    }

    #[test]
    fn stream_trace_writes_entries_and_result() {
        let mut sink: Vec<u8> = Vec::new();
        let outcome = stream_trace_into(&let_binding(), 10_000, false, &mut sink);
        assert_eq!(outcome, Ok(String::new()));
        let text = String::from_utf8(sink).expect("trace is utf-8");
        assert!(text.starts_with("0: "), "trace was: {text}");
        assert!(text.contains("result: 42"), "trace was: {text}");
    }

    #[test]
    fn stream_trace_reports_entry_write_failure() {
        let mut sink = BrokenSink {
            reject_writes: true,
        };
        let outcome = stream_trace_into(&let_binding(), 10_000, false, &mut sink);
        let message = outcome.expect_err("write failure is reported");
        assert!(
            message.starts_with("error: failed to write trace: sink rejected write"),
            "message was: {message}"
        );
    }

    #[test]
    fn stream_trace_reports_flush_failure() {
        let mut sink = BrokenSink {
            reject_writes: false,
        };
        let outcome = stream_trace_into(&let_binding(), 10_000, true, &mut sink);
        let message = outcome.expect_err("flush failure is reported");
        assert!(
            message.starts_with("error: failed to write trace: sink rejected flush"),
            "message was: {message}"
        );
    }

    #[test]
    fn run_cli_without_path_fails() {
        let cli = Cli {
            command: None,
            path: None,
            dump: false,
            dump_dot: false,
            stage: None,
            core: false,
            fuel: None,
        };
        assert!(!is_success(run_cli(&cli)));
    }

    #[test]
    fn run_cli_evaluates_fixtures() {
        let arithmetic = fixture("arithmetic.par");
        let imports = fixture("import_main.par");
        assert!(is_success(run_args(&[arithmetic.as_str()])));
        assert!(is_success(run_args(&["--core", arithmetic.as_str()])));
        assert!(is_success(run_args(&[imports.as_str()])));
        assert!(is_success(run_args(&["--core", imports.as_str()])));
    }

    #[test]
    fn run_cli_dumps_every_stage() {
        let mvp = fixture("mvp.par");
        for stage in ["parsed", "typed", "core", "lint"] {
            let text = run_args(&["--dump", "--stage", stage, mvp.as_str()]);
            assert!(is_success(text), "{stage}");
            let dot = run_args(&["--dump-dot", "--stage", stage, mvp.as_str()]);
            assert!(is_success(dot), "{stage}");
        }
        let imports = fixture("import_main.par");
        assert!(is_success(run_args(&["--dump", imports.as_str()])));
    }

    #[test]
    fn run_cli_traces_fixtures() {
        let bound = fixture("let_binding.par");
        let arithmetic = fixture("arithmetic.par");
        assert!(is_success(run_args(&["trace", bound.as_str()])));
        let limited = run_args(&["trace", "--fuel", "1", arithmetic.as_str()]);
        assert!(!is_success(limited));
    }

    #[test]
    fn run_cli_reports_failures() {
        let missing = fixture("does_not_exist.par");
        assert!(!is_success(run_args(&[missing.as_str()])));
        assert!(!is_success(run_on_source("type_error", "1 + true", &[])));
        let spin = "let spin = rec f -> fun n -> if n < 0 then 0 else f (n + 1);\nspin 0";
        let surface = run_on_source("surface_fuel", spin, &["--fuel", "1000"]);
        assert!(!is_success(surface));
        let core = run_on_source("core_fuel", spin, &["--core", "--fuel", "1000"]);
        assert!(!is_success(core));
    }

    #[test]
    fn stack_exit_code_maps_worker_failure() {
        assert!(is_success(stack_exit_code(Ok(ExitCode::SUCCESS))));
        let io_error = std::io::Error::other("no threads");
        let spawn = parlang::EvaluatorStackError::Spawn(io_error);
        assert!(!is_success(stack_exit_code(Err(spawn))));
    }

    #[test]
    fn report_surface_maps_every_outcome() {
        let program = parlang::parse_program("1").expect("program parses");
        let loaded = Loaded::Plain(program);
        let shown = report_surface(&loaded, Ok(Ok("1".to_string())));
        assert!(is_success(shown));
        let failed = report_surface(&loaded, Ok(Err("eval error: boom".to_string())));
        assert!(!is_success(failed));
        let panicked = parlang::EvaluatorStackError::WorkerPanicked(None);
        assert!(!is_success(report_surface(&loaded, Err(panicked))));
    }
}
