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
