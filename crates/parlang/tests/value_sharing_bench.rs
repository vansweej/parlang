//! Contained value-sharing measurement harness.
//!
//! This integration-test crate installs a counting `#[global_allocator]`, so it
//! lives in its own file: the allocator must neither affect nor be polluted by
//! any other test crate. Front-end work (linking, type checking, elaboration)
//! runs before `reset_peak`, so a `Measurement` covers evaluation only. A hard
//! cap (`CAP_BYTES`) makes allocation fail, aborting the process, as a safety
//! net in addition to the systemd `MemoryMax`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use parlang::pipeline::{core_of_program, link_file_imports, prepare_surface};
use parlang::{eval_program_with_fuel, run_on_evaluator_stack, Environment};

/// Live-byte ceiling above which every allocation fails (3 GiB).
const CAP_BYTES: usize = 3 << 30;

/// Input sizes of each measured series.
const SIZES: [usize; 4] = [100, 200, 400, 800];

/// User-defined non-tail `mymap`; the prelude `map` is a `Functor` method.
const MAP_DECL: &str = "let mymap = rec m -> fun f -> fun xs -> (match xs with | Nil -> Nil | Cons h t -> Cons (f h) (m f t));";

/// Two-parameter non-tail recursion returning the list length plus `k`.
const GO_DECL: &str =
    "let go = rec g -> fun k -> fun xs -> (match xs with | Nil -> k | Cons h t -> 1 + g k t);";

/// Builds a list of `k` chars at runtime, without a string literal.
const MK_DECL: &str = "let mk = rec r -> fun k -> (if k == 0 then Nil else Cons 'a' (r (k - 1)));";

/// Number of `1` terms in the inert branch of `PaddedSmall`.
const PAD_SMALL: usize = 1;

/// Number of `1` terms in the inert branch of `PaddedLarge`; the left-nested
/// `+` chain stays far below the parser nesting limit.
const PAD_LARGE: usize = 128;

/// Upper bound, in hundredths, on the `PaddedLarge` over `PaddedSmall`
/// allocation ratio at the same `n`, on both evaluators. Both share function
/// bodies across calls: Core terms share their children through `Rc`, and
/// the surface evaluator copies a `rec` body once, when it builds the
/// recursive closure, and shares it on every saturated call. The padding
/// therefore adds a constant, not a per-call cost (Core near 100, surface
/// near 105 hundredths at `n = 200`; Core was near 860 while it copied the
/// body on every call). Only surface partial application still copies a
/// residual body per call, and this workload never does it.
const PADDED_MAX_RATIO: usize = 120;

/// Lower bound, in hundredths, on the `PartialLarge` over `PartialSmall`
/// and `CurriedLarge` over `CurriedSmall` surface allocation ratios at
/// `n = 200`. It proves the surface evaluator still copies a function body
/// per call on these workloads (predicted near 500 to 1000 hundredths). A
/// red lower bound is a finding: stop and report, never loosen it.
const COPY_MIN_RATIO: usize = 150;

/// Curried two-parameter recursion whose result is `n`. The inner `fun`
/// holds an inert `if false` branch of `pad` `1` terms: it is never
/// evaluated, so allocations grow with `pad` only through copies of the
/// function body.
fn padded_source(pad: usize, n: usize) -> String {
    let padding = vec!["1"; pad].join(" + ");
    format!("let padrec = rec p -> fun d -> fun k -> (if k == 0 then d else (if false then {padding} else 1 + p d (k - 1)));\npadrec 0 {n}")
}

/// Curried recursion whose result is `n` and which partially applies itself
/// once per call: `let g = p d in g (k - 1)` keeps `p d` from being
/// flattened into a saturated call. The inert `if false` branch holds `pad`
/// `1` terms, so allocations grow with `pad` only through copies of the
/// residual body that partial application builds.
fn partial_source(pad: usize, n: usize) -> String {
    let padding = vec!["1"; pad].join(" + ");
    format!("let padpart = rec p -> fun d -> fun k -> (if k == 0 then d else (if false then {padding} else 1 + (let g = p d in g (k - 1))));\npadpart 0 {n}")
}

/// A non-recursive curried `padfun`, applied to both of its arguments once
/// per step of an `n`-step recursion whose result is `n`. The inert
/// `if false` branch holds `pad` `1` terms, so allocations grow with `pad`
/// only through copies of the inner `fun` body on each call.
fn curried_source(pad: usize, n: usize) -> String {
    let padding = vec!["1"; pad].join(" + ");
    format!("let padfun = fun d -> fun k -> (if false then {padding} else d + k);\nlet padcount = rec c -> fun k -> if k == 0 then 0 else padfun 1 (c (k - 1));\npadcount {n}")
}

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static FILE_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Serialises measurements so concurrent tests never share the counters.
static MEASURE_LOCK: Mutex<()> = Mutex::new(());

/// Counting wrapper around `System` that tracks live and peak bytes.
struct CountingAllocator;

/// Reserves `size` live bytes; returns the new live total, or `None` (with
/// the reservation undone) when it would exceed `CAP_BYTES`.
fn reserve(size: usize) -> Option<usize> {
    let now = CURRENT
        .fetch_add(size, Ordering::Relaxed)
        .saturating_add(size);
    if now > CAP_BYTES {
        CURRENT.fetch_sub(size, Ordering::Relaxed);
        return None;
    }
    Some(now)
}

/// Records a successful allocation that brought the live total to `now`.
fn record(now: usize) {
    ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    PEAK.fetch_max(now, Ordering::Relaxed);
}

// SAFETY: every call forwards to `System` with the caller's layout unchanged;
// the counters are atomics and never influence the returned pointers.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let Some(now) = reserve(layout.size()) else {
            return std::ptr::null_mut();
        };
        let ptr = System.alloc(layout);
        if ptr.is_null() {
            CURRENT.fetch_sub(layout.size(), Ordering::Relaxed);
        } else {
            record(now);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
        CURRENT.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let old_size = layout.size();
        if new_size <= old_size {
            let moved = System.realloc(ptr, layout, new_size);
            if !moved.is_null() {
                CURRENT.fetch_sub(old_size - new_size, Ordering::Relaxed);
                ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
            }
            return moved;
        }
        let growth = new_size - old_size;
        let Some(now) = reserve(growth) else {
            return std::ptr::null_mut();
        };
        let moved = System.realloc(ptr, layout, new_size);
        if moved.is_null() {
            CURRENT.fetch_sub(growth, Ordering::Relaxed);
        } else {
            record(now);
        }
        moved
    }
}

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

/// Allocation figures since the last `reset_peak`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Usage {
    peak_bytes: usize,
    allocations: usize,
}

/// Baseline live bytes recorded by `reset_peak`.
static BASELINE: AtomicUsize = AtomicUsize::new(0);

/// Starts a measurement window at the current live byte count.
fn reset_peak() {
    let live = CURRENT.load(Ordering::Relaxed);
    BASELINE.store(live, Ordering::Relaxed);
    PEAK.store(live, Ordering::Relaxed);
    ALLOCATIONS.store(0, Ordering::Relaxed);
}

/// Peak bytes above the window baseline and allocations in the window.
fn snapshot() -> Usage {
    let peak = PEAK.load(Ordering::Relaxed);
    Usage {
        peak_bytes: peak.saturating_sub(BASELINE.load(Ordering::Relaxed)),
        allocations: ALLOCATIONS.load(Ordering::Relaxed),
    }
}

/// Which evaluator runs the workload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Evaluator {
    Surface,
    Core,
}

/// A list-processing program over a string of `n` characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Workload {
    /// Prelude `length s`.
    PreludeLength,
    /// User `mymap` with the identity, then `length`.
    MapThenLength,
    /// Two-parameter non-tail recursion `go 0 s`.
    TwoParamRecursion,
    /// Prelude `length` of a list built at runtime by the recursive `mk`
    /// function; no string literal is involved.
    GeneratedLength,
    /// `padded_source` with `PAD_SMALL` padding terms.
    PaddedSmall,
    /// `padded_source` with `PAD_LARGE` padding terms.
    PaddedLarge,
    /// `partial_source` with `PAD_SMALL` padding terms.
    PartialSmall,
    /// `partial_source` with `PAD_LARGE` padding terms.
    PartialLarge,
    /// `curried_source` with `PAD_SMALL` padding terms.
    CurriedSmall,
    /// `curried_source` with `PAD_LARGE` padding terms.
    CurriedLarge,
}

impl Workload {
    /// The program source at size `n`: a string of `n` `a` characters, a
    /// list of `n` elements built at runtime, or an `n`-step `padded_source`
    /// recursion; its result is the `Int` `n`.
    fn source(self, n: usize) -> String {
        let text = "a".repeat(n);
        match self {
            Workload::PreludeLength => format!("length \"{text}\""),
            Workload::MapThenLength => {
                format!("{MAP_DECL}\nlength (mymap (fun c -> c) \"{text}\")")
            }
            Workload::TwoParamRecursion => format!("{GO_DECL}\ngo 0 \"{text}\""),
            Workload::GeneratedLength => format!("{MK_DECL}\nlength (mk {n})"),
            Workload::PaddedSmall => padded_source(PAD_SMALL, n),
            Workload::PaddedLarge => padded_source(PAD_LARGE, n),
            Workload::PartialSmall => partial_source(PAD_SMALL, n),
            Workload::PartialLarge => partial_source(PAD_LARGE, n),
            Workload::CurriedSmall => curried_source(PAD_SMALL, n),
            Workload::CurriedLarge => curried_source(PAD_LARGE, n),
        }
    }
}

/// One evaluation measurement; `result_text` is the rendered `Int` result.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Measurement {
    peak_eval_bytes: usize,
    allocations: usize,
    result_text: String,
}

/// A fresh temporary `.par` path unique to this process and call.
fn temp_source_path() -> PathBuf {
    let serial = FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = format!("parlang-value-sharing-{}-{serial}.par", std::process::id());
    std::env::temp_dir().join(name)
}

/// Measures `workload` at size `n` on `evaluator`, serialised by
/// `MEASURE_LOCK`. Linking, the front end, evaluation and every drop run on
/// the 256 MiB evaluator stack, because they recurse once per character of
/// the desugared string literal; only the `Send` result crosses back.
fn measure(evaluator: Evaluator, workload: Workload, n: usize) -> Result<Measurement, String> {
    let _lock = MEASURE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    run_on_evaluator_stack(move || measure_on_current_thread(evaluator, workload, n))
        .map_err(|e| format!("evaluator stack: {e}"))?
}

/// Links `workload` at size `n` with the implicit prelude (file mode), runs
/// the front end, then measures only the evaluation on the evaluator stack.
/// The result is reduced to its `Int` text; the list is never printed.
fn measure_on_current_thread(
    evaluator: Evaluator,
    workload: Workload,
    n: usize,
) -> Result<Measurement, String> {
    let source = workload.source(n);
    let path = temp_source_path();
    std::fs::write(&path, &source).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let linked = link_file_imports(&path, &source);
    let _ = std::fs::remove_file(&path);
    let program = linked?
        .ok_or_else(|| "workload does not parse".to_string())?
        .program;
    let outcome = match evaluator {
        Evaluator::Surface => {
            let (runnable, _shown) = prepare_surface(&program)?;
            run_on_evaluator_stack(move || {
                reset_peak();
                let result = eval_program_with_fuel(&runnable, &Environment::new(), None);
                let usage = snapshot();
                match result {
                    Ok(parlang::Value::Int(value)) => Ok((usage, value.to_string())),
                    Ok(_) => Err("surface result is not an Int".to_string()),
                    Err(e) => Err(format!("surface eval error: {e}")),
                }
            })
        }
        Evaluator::Core => {
            // Core terms share their children through `Rc`, so they are not
            // `Send`: elaborate on the worker, before the window opens.
            run_on_evaluator_stack(move || {
                let term = core_of_program(&program)?.term;
                reset_peak();
                let result = parlang_core::eval(&term, &parlang_core::Environment::new());
                let usage = snapshot();
                match result {
                    Ok(parlang_core::Value::Int(value)) => Ok((usage, value.to_string())),
                    Ok(_) => Err("core result is not an Int".to_string()),
                    Err(e) => Err(format!("core eval error: {e}")),
                }
            })
        }
    };
    let (usage, result_text) = outcome.map_err(|e| format!("evaluator stack: {e}"))??;
    Ok(Measurement {
        peak_eval_bytes: usage.peak_bytes,
        allocations: usage.allocations,
        result_text,
    })
}

/// `current / previous` in hundredths, or `None` when `previous` is zero.
fn growth_ratio_percent(previous: usize, current: usize) -> Option<usize> {
    current.checked_mul(100)?.checked_div(previous)
}

/// `growth_ratio_percent` rendered as `x.yy`.
fn ratio_text(previous: usize, current: usize) -> String {
    match growth_ratio_percent(previous, current) {
        Some(percent) => format!("{}.{:02}", percent / 100, percent % 100),
        None => "n/a".to_string(),
    }
}

/// The item every `TypecheckShape` repeats: its substitution binds `f` to a
/// boxed three-argument function type, so copying a substitution that holds
/// many such bindings allocates once per box.
const TYPECHECK_ITEM: &str = "(fun f -> 1) (fun a -> fun b -> fun c -> a)";

/// Report sizes of `TypecheckShape::ApplicationSpine`, which opens one parser
/// nesting level per parameter and must stay below `MAX_PARSE_NESTING`.
const SPINE_SIZES: [usize; 3] = [100, 200, 400];

/// A type-check-only program of `n` repetitions of `TYPECHECK_ITEM`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypecheckShape {
    /// One tuple of `n` items.
    WideTuple,
    /// `n` items joined by `+`.
    BinopChain,
    /// One record literal with the fields `f0` up to the `n`th.
    WideRecord,
    /// One `match` with `n` integer-literal arms and a wildcard arm.
    ManyArms,
    /// A curried lambda of `n` parameters applied to `n` arguments.
    ApplicationSpine,
    /// `n` top-level declarations followed by `0`.
    TopLevelDecls,
}

impl TypecheckShape {
    /// The program source of this shape at size `n`.
    fn source(self, n: usize) -> String {
        match self {
            TypecheckShape::WideTuple => format!("({})", vec![TYPECHECK_ITEM; n].join(", ")),
            TypecheckShape::BinopChain => vec![TYPECHECK_ITEM; n].join(" + "),
            TypecheckShape::WideRecord => {
                let fields: Vec<String> =
                    (0..n).map(|i| format!("f{i}: {TYPECHECK_ITEM}")).collect();
                format!("{{ {} }}", fields.join(", "))
            }
            TypecheckShape::ManyArms => {
                let arms: Vec<String> = (0..n)
                    .map(|i| format!(" | {i} -> {TYPECHECK_ITEM}"))
                    .collect();
                format!("match 0 with{} | _ -> 0", arms.concat())
            }
            TypecheckShape::ApplicationSpine => {
                let params: Vec<String> = (0..n).map(|i| format!("fun x{i} -> ")).collect();
                format!("({}0){}", params.concat(), " 1".repeat(n))
            }
            TypecheckShape::TopLevelDecls => {
                let decls: Vec<String> = (0..n)
                    .map(|i| format!("let v{i} = {TYPECHECK_ITEM};\n"))
                    .collect();
                format!("{}0", decls.concat())
            }
        }
    }
}

/// Allocations made while type checking `shape` at size `n`; parsing runs
/// before the window opens. Serialised by `MEASURE_LOCK` and run on the
/// evaluator stack, because the operator chain and the lambda spine nest
/// `n` deep.
fn typecheck_allocations(shape: TypecheckShape, n: usize) -> Result<usize, String> {
    let _lock = MEASURE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    run_on_evaluator_stack(move || -> Result<usize, String> {
        let program = parlang::parse_program(&shape.source(n))?;
        reset_peak();
        let checked = parlang::typecheck_program_typed(&program);
        let allocations = snapshot().allocations;
        checked.map_err(|e| format!("{shape:?} at {n}: {e}"))?;
        Ok(allocations)
    })
    .map_err(|e| format!("evaluator stack: {e}"))?
}

/// The second allocation increment over the first, in hundredths:
/// `(large - medium) * 100 / (medium - small)`. Constant costs cancel, so a
/// linear count gives about 200 for doubling sizes and a quadratic one about
/// 400. An error when the counts do not grow.
fn increment_ratio_percent(small: usize, medium: usize, large: usize) -> Result<usize, String> {
    let first = medium
        .checked_sub(small)
        .filter(|delta| *delta > 0)
        .ok_or_else(|| format!("allocations did not grow: {small} -> {medium}"))?;
    let second = large
        .checked_sub(medium)
        .ok_or_else(|| format!("allocations shrank: {medium} -> {large}"))?;
    second
        .checked_mul(100)
        .and_then(|scaled| scaled.checked_div(first))
        .ok_or_else(|| "increment ratio overflowed".to_string())
}

/// Assert that the type-check allocation count of `shape` grows linearly:
/// over the sizes 200, 400 and 800 the second increment must stay under 270
/// hundredths of the first. Locking and the evaluator stack are handled
/// inside `typecheck_allocations`.
fn assert_typecheck_linear(shape: TypecheckShape) -> Result<(), String> {
    let small = typecheck_allocations(shape, 200)?;
    let medium = typecheck_allocations(shape, 400)?;
    let large = typecheck_allocations(shape, 800)?;
    let ratio = increment_ratio_percent(small, medium, large)?;
    assert!(
        ratio < 270,
        "{shape:?}: allocations {small} -> {medium} -> {large} (increment ratio {ratio} hundredths)"
    );
    Ok(())
}

/// Type checking composes its substitutions in place and shares one
/// fresh-variable counter, so the allocation count of a wide tuple and of a
/// long `+` chain grows linearly (see `assert_typecheck_linear`). Cloning
/// the accumulated substitution for every item, and rescanning it to
/// resynchronise the counter, made both quadratic (about 400). Top-level
/// declarations are linear too: the binding tables are `Rc`-shared and
/// copied on write, cached variable sets let a substitution skip a closed
/// top-level table, and generalisation builds one free-variable set per
/// declaration. Copying every binding on each environment clone made them
/// quadratic (about 370).
#[test]
fn typecheck_allocation_count_is_linear() -> Result<(), String> {
    for shape in [TypecheckShape::WideTuple, TypecheckShape::BinopChain] {
        assert_typecheck_linear(shape)?;
    }
    assert_typecheck_linear(TypecheckShape::TopLevelDecls)
}

/// Report only: the type-check allocation count of every `TypecheckShape`
/// with the growth factor from the previous size (`SPINE_SIZES` for
/// `ApplicationSpine`, `SIZES` otherwise). `ApplicationSpine` stays
/// quadratic because every typed node stores its full type, whose size
/// grows with the spine, and `ManyArms` also runs the match coverage
/// checker, so neither is asserted.
#[test]
#[ignore = "type-check allocation report: run with --ignored --nocapture --test-threads=1"]
fn typecheck_allocation_report() -> Result<(), String> {
    for shape in [
        TypecheckShape::WideTuple,
        TypecheckShape::BinopChain,
        TypecheckShape::WideRecord,
        TypecheckShape::ManyArms,
        TypecheckShape::ApplicationSpine,
        TypecheckShape::TopLevelDecls,
    ] {
        let sizes: &[usize] = if shape == TypecheckShape::ApplicationSpine {
            &SPINE_SIZES
        } else {
            &SIZES
        };
        let mut previous: Option<usize> = None;
        for &n in sizes {
            let allocations = typecheck_allocations(shape, n)?;
            let growth =
                previous.map_or_else(|| "-".to_string(), |before| ratio_text(before, allocations));
            println!("{shape:?} n={n}: allocations {allocations} (x{growth})");
            previous = Some(allocations);
        }
    }
    Ok(())
}

/// Peak evaluation memory grows at most linearly: doubling the input from
/// 200 to 400 characters must less than triple `peak_eval_bytes` for every
/// evaluator and workload.
#[test]
fn value_sharing_is_linear() -> Result<(), String> {
    for evaluator in [Evaluator::Surface, Evaluator::Core] {
        for workload in [
            Workload::PreludeLength,
            Workload::MapThenLength,
            Workload::TwoParamRecursion,
        ] {
            let small = measure(evaluator, workload, 200)?;
            let large = measure(evaluator, workload, 400)?;
            assert_eq!(small.result_text, "200");
            assert_eq!(large.result_text, "400");
            let ratio = growth_ratio_percent(small.peak_eval_bytes, large.peak_eval_bytes);
            assert!(
                matches!(ratio, Some(percent) if percent < 300),
                "{evaluator:?} {workload:?}: peak {} -> {} (ratio {ratio:?} hundredths)",
                small.peak_eval_bytes,
                large.peak_eval_bytes
            );
        }
    }
    Ok(())
}

/// Control workload: the Core allocation count of a list built at runtime
/// (no string literal) grows linearly, doubling `n` from 200 to 400 must
/// less than triple it. It does not depend on how the machine evaluates the
/// constructor-argument terms of a long literal, so it isolates that cost
/// from the list traversal. Locking and the evaluator stack are handled
/// inside `measure`.
#[test]
fn core_allocations_linear_without_literal() -> Result<(), String> {
    let small = measure(Evaluator::Core, Workload::GeneratedLength, 200)?;
    let large = measure(Evaluator::Core, Workload::GeneratedLength, 400)?;
    assert_eq!(small.result_text, "200");
    assert_eq!(large.result_text, "400");
    assert!(
        matches!(
            growth_ratio_percent(small.allocations, large.allocations),
            Some(percent) if percent < 300
        ),
        "Core GeneratedLength: allocations {} -> {}",
        small.allocations,
        large.allocations
    );
    Ok(())
}

/// The Core allocation count of the string-literal workloads grows
/// linearly: doubling `n` from 200 to 400 must less than triple it. The
/// machine moves constructor, primitive and `if` argument terms into its
/// frames; cloning them made the count quadratic (about 360 hundredths
/// here). Locking and the evaluator stack are handled inside `measure`.
#[test]
fn core_allocation_count_is_linear() -> Result<(), String> {
    for workload in [
        Workload::PreludeLength,
        Workload::MapThenLength,
        Workload::TwoParamRecursion,
    ] {
        let small = measure(Evaluator::Core, workload, 200)?;
        let large = measure(Evaluator::Core, workload, 400)?;
        assert_eq!(small.result_text, "200");
        assert_eq!(large.result_text, "400");
        let ratio = growth_ratio_percent(small.allocations, large.allocations);
        assert!(
            matches!(ratio, Some(percent) if percent < 300),
            "Core {workload:?}: allocations {} -> {} (ratio {ratio:?} hundredths)",
            small.allocations,
            large.allocations
        );
    }
    Ok(())
}

/// Non-tail countdown: `f k` evaluates to `k`, with `k` pending `1 + _`
/// frames at its deepest point and no list, string or closure environment
/// in any printed state.
const COUNTDOWN_DECL: &str = "let f = rec g -> fun k -> if k < 1 then 0 else 1 + g (k - 1);";

/// Measures streaming the raw Core trace of `f n` (`COUNTDOWN_DECL`): each
/// state is cloned, rendered as a raw line, counted and dropped, as
/// `pipeline::trace_core_to` does. Returns the measurement and the total
/// rendered bytes. Serialised by `MEASURE_LOCK`, run on the evaluator stack.
fn measure_streamed_trace(n: usize) -> Result<(Measurement, usize), String> {
    let _lock = MEASURE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    run_on_evaluator_stack(move || measure_streamed_trace_on_current_thread(n))
        .map_err(|e| format!("evaluator stack: {e}"))?
}

/// `measure_streamed_trace` on the current (evaluator-stack) thread.
fn measure_streamed_trace_on_current_thread(n: usize) -> Result<(Measurement, usize), String> {
    let program = parlang::parse_program(&format!("{COUNTDOWN_DECL}\nf {n}"))?;
    let term = core_of_program(&program)?.term;
    let env = parlang_core::Environment::new();
    let mut bytes = 0_usize;
    reset_peak();
    let result = parlang_core::machine::trace_with(
        &term,
        &env,
        None,
        parlang_core::machine::State::clone,
        |kind, state| {
            let line = format!("[{kind}] {state}\n");
            bytes = bytes.saturating_add(line.len());
        },
    );
    let usage = snapshot();
    let result_text = match result {
        Ok(parlang_core::Value::Int(value)) => value.to_string(),
        Ok(_) => return Err("trace result is not an Int".to_string()),
        Err(e) => return Err(format!("trace error: {e}")),
    };
    let measurement = Measurement {
        peak_eval_bytes: usage.peak_bytes,
        allocations: usage.allocations,
        result_text,
    };
    Ok((measurement, bytes))
}

/// A streamed Core trace keeps peak memory linear: doubling `n` from 200 to
/// 400 must less than triple the peak (one state, its clone and one line are
/// alive, all linear in the `1 + _` frame depth). The total rendered text is
/// quadratic and must more than triple: the sum of the states is what the
/// collecting `trace` kept alive as `TraceStep` clones (about 400
/// hundredths).
#[test]
fn trace_memory_is_linear() -> Result<(), String> {
    let (small, small_bytes) = measure_streamed_trace(200)?;
    let (large, large_bytes) = measure_streamed_trace(400)?;
    assert_eq!(small.result_text, "200");
    assert_eq!(large.result_text, "400");
    let text_ratio = growth_ratio_percent(small_bytes, large_bytes);
    assert!(
        matches!(text_ratio, Some(percent) if percent > 300),
        "rendered bytes {small_bytes} -> {large_bytes} (ratio {text_ratio:?} hundredths)"
    );
    let ratio = growth_ratio_percent(small.peak_eval_bytes, large.peak_eval_bytes);
    assert!(
        matches!(ratio, Some(percent) if percent < 300),
        "trace peak {} -> {} (ratio {ratio:?} hundredths)",
        small.peak_eval_bytes,
        large.peak_eval_bytes
    );
    Ok(())
}

/// Measures `PaddedSmall` and `PaddedLarge` at `n = 200` on `evaluator`,
/// prints both allocation counts and their ratio for the record, and returns
/// the ratio in hundredths. Locking and the evaluator stack are handled
/// inside `measure`.
fn body_size_ratio(evaluator: Evaluator) -> Result<usize, String> {
    pair_ratio(evaluator, Workload::PaddedSmall, Workload::PaddedLarge)
}

/// Measures the `small` and `large` workloads at `n = 200` on `evaluator`.
/// Both must evaluate to `200`. Prints both allocation counts and their
/// ratio for the record, then returns the ratio in hundredths. Locking and
/// the evaluator stack are handled inside `measure`.
fn pair_ratio(evaluator: Evaluator, small: Workload, large: Workload) -> Result<usize, String> {
    let small_run = measure(evaluator, small, 200)?;
    let large_run = measure(evaluator, large, 200)?;
    assert_eq!(small_run.result_text, "200");
    assert_eq!(large_run.result_text, "200");
    eprintln!(
        "{evaluator:?} {small:?} -> {large:?} allocations {} -> {} (ratio {})",
        small_run.allocations,
        large_run.allocations,
        ratio_text(small_run.allocations, large_run.allocations)
    );
    growth_ratio_percent(small_run.allocations, large_run.allocations)
        .ok_or_else(|| format!("{evaluator:?} {small:?} -> {large:?}: no allocations"))
}

/// Surface body-size bound: the surface evaluator shares a `rec` body on
/// saturated calls, so `PaddedLarge` over `PaddedSmall` allocations must
/// stay below `PADDED_MAX_RATIO` hundredths.
#[test]
fn surface_body_size_allocation_ratio_is_flat() -> Result<(), String> {
    let ratio = body_size_ratio(Evaluator::Surface)?;
    assert!(
        ratio < PADDED_MAX_RATIO,
        "Surface body size: PaddedLarge over PaddedSmall allocation ratio {ratio} hundredths"
    );
    Ok(())
}

/// Core body-size bound: Core terms share their children, so entering a
/// closure body copies one node at most, and `PaddedLarge` over
/// `PaddedSmall` allocations must stay below `PADDED_MAX_RATIO` hundredths.
/// While every call copied the body, this ratio was near 860 hundredths.
#[test]
fn core_body_size_allocation_ratio_is_flat() -> Result<(), String> {
    let ratio = body_size_ratio(Evaluator::Core)?;
    assert!(
        ratio < PADDED_MAX_RATIO,
        "Core body size: PaddedLarge over PaddedSmall allocation ratio {ratio} hundredths"
    );
    Ok(())
}

/// Surface partial-application copy detector: `p d` under-applies the
/// recursive closure once per call, and the surface evaluator copies the
/// residual body each time, so `PartialLarge` over `PartialSmall`
/// allocations must exceed `COPY_MIN_RATIO` hundredths. A red lower bound is
/// a finding: stop and report, never loosen it.
#[test]
fn surface_partial_application_ratio_detects_copy() -> Result<(), String> {
    let ratio = pair_ratio(
        Evaluator::Surface,
        Workload::PartialSmall,
        Workload::PartialLarge,
    )?;
    assert!(
        ratio > COPY_MIN_RATIO,
        "Surface partial application ratio {ratio} hundredths"
    );
    Ok(())
}

/// Surface curried-call copy detector: each full call of the curried
/// `padfun` evaluates its inner `fun` and copies that body, so
/// `CurriedLarge` over `CurriedSmall` allocations must exceed
/// `COPY_MIN_RATIO` hundredths. A red lower bound is a finding: stop and
/// report, never loosen it.
#[test]
fn surface_curried_call_ratio_detects_copy() -> Result<(), String> {
    let ratio = pair_ratio(
        Evaluator::Surface,
        Workload::CurriedSmall,
        Workload::CurriedLarge,
    )?;
    assert!(
        ratio > COPY_MIN_RATIO,
        "Surface curried call ratio {ratio} hundredths"
    );
    Ok(())
}

/// Core control for partial application: Core terms share their children,
/// so `PartialLarge` over `PartialSmall` allocations must stay below
/// `PADDED_MAX_RATIO` hundredths. A red bound is a finding: stop and
/// report, never loosen it.
#[test]
fn core_partial_application_ratio_is_flat() -> Result<(), String> {
    let ratio = pair_ratio(
        Evaluator::Core,
        Workload::PartialSmall,
        Workload::PartialLarge,
    )?;
    assert!(
        ratio < PADDED_MAX_RATIO,
        "Core partial application ratio {ratio} hundredths"
    );
    Ok(())
}

/// Core control for curried calls: Core terms share their children, so
/// `CurriedLarge` over `CurriedSmall` allocations must stay below
/// `PADDED_MAX_RATIO` hundredths. A red bound is a finding: stop and
/// report, never loosen it.
#[test]
fn core_curried_call_ratio_is_flat() -> Result<(), String> {
    let ratio = pair_ratio(
        Evaluator::Core,
        Workload::CurriedSmall,
        Workload::CurriedLarge,
    )?;
    assert!(
        ratio < PADDED_MAX_RATIO,
        "Core curried call ratio {ratio} hundredths"
    );
    Ok(())
}

#[test]
#[ignore = "measurement report: run with --ignored --nocapture --test-threads=1 inside the memory-contained wrapper"]
fn value_sharing_report() {
    let mut out = std::io::stdout();
    let mut failures: Vec<String> = Vec::new();
    for evaluator in [Evaluator::Surface, Evaluator::Core] {
        for workload in [
            Workload::PreludeLength,
            Workload::MapThenLength,
            Workload::TwoParamRecursion,
            Workload::GeneratedLength,
            Workload::PaddedSmall,
            Workload::PaddedLarge,
            Workload::PartialSmall,
            Workload::PartialLarge,
            Workload::CurriedSmall,
            Workload::CurriedLarge,
        ] {
            let mut previous: Option<usize> = None;
            let mut previous_allocs: Option<usize> = None;
            for n in SIZES {
                if previous.is_some_and(|peak| peak > CAP_BYTES / 5) {
                    println!("{evaluator:?} {workload:?} n={n}: skipped: projected over cap");
                    let _ = out.flush();
                    continue;
                }
                let row = match measure(evaluator, workload, n) {
                    Ok(row) => row,
                    Err(e) => {
                        let line = format!("{evaluator:?} {workload:?} n={n}: error: {e}");
                        println!("{line}");
                        let _ = out.flush();
                        failures.push(line);
                        break;
                    }
                };
                if row.result_text != n.to_string() {
                    let line = format!(
                        "{evaluator:?} {workload:?} n={n}: MISMATCH expected {n} got {}",
                        row.result_text
                    );
                    println!("{line}");
                    let _ = out.flush();
                    failures.push(line);
                    break;
                }
                let ratio = previous.map_or_else(
                    || "-".to_string(),
                    |prev| ratio_text(prev, row.peak_eval_bytes),
                );
                let alloc_ratio = previous_allocs
                    .map_or_else(|| "-".to_string(), |prev| ratio_text(prev, row.allocations));
                println!(
                    "{evaluator:?} {workload:?} n={n}: peak_bytes={} allocs={} ratio={ratio} alloc_ratio={alloc_ratio}",
                    row.peak_eval_bytes, row.allocations
                );
                let _ = out.flush();
                previous = Some(row.peak_eval_bytes);
                previous_allocs = Some(row.allocations);
            }
        }
    }
    assert!(
        failures.is_empty(),
        "value-sharing report had {} failing rows:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
