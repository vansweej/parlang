#!/usr/bin/env bash
# Measure line coverage of crates/*/src with cargo-llvm-cov and enforce a
# floor of COVERAGE_MIN percent (default 90) for the workspace and for each
# crate (parlang, parlang-core, parlang-driver). Only test sources under
# crates/*/tests are ignored; no source file is excluded. Reports go to
# COVERAGE_OUT (default /tmp/parlang-coverage-llvmcov): lcov.info and
# html/index.html. Exits 1 when any floor is missed.
# Note: in-file #[cfg(test)] modules under src/ are counted (cargo-llvm-cov has no stable per-function exclusion).
set -euo pipefail

# Instrumentation enlarges stack frames; give each test thread 64 MiB.
export RUST_MIN_STACK="${RUST_MIN_STACK:-67108864}"

COVERAGE_MIN="${COVERAGE_MIN:-90}"
OUT="${COVERAGE_OUT:-/tmp/parlang-coverage-llvmcov}"
IGNORE_REGEX='crates/[^/]+/tests/'

case "$COVERAGE_MIN" in
  '' | *[!0-9]*)
    echo "COVERAGE_MIN must be a non-negative integer, got '$COVERAGE_MIN'" >&2
    exit 2
    ;;
esac

mkdir -p "$OUT"

cargo llvm-cov clean --workspace

cargo llvm-cov --workspace --no-report -- --test-threads=4

cargo llvm-cov report \
  --ignore-filename-regex "$IGNORE_REGEX" \
  --lcov --output-path "$OUT/lcov.info"

cargo llvm-cov report \
  --ignore-filename-regex "$IGNORE_REGEX" \
  --html --output-dir "$OUT"

echo "lcov: $OUT/lcov.info"
echo "html: $OUT/html/index.html"
echo

awk -v min="$COVERAGE_MIN" '
BEGIN { printf "%8s %15s %s\n", "PERCENT", "HIT/LINES", "FILE" }
/^SF:/ { file = substr($0, 4); lf = 0; lh = 0; next }
/^LF:/ { lf = substr($0, 4) + 0; next }
/^LH:/ { lh = substr($0, 4) + 0; next }
/^end_of_record/ {
  if (match(file, /\/crates\/[^\/]+\/src\//)) {
    crate = substr(file, RSTART + 8, RLENGTH - 13)
    rel = substr(file, RSTART + 1)
    crate_lf[crate] += lf
    crate_lh[crate] += lh
    total_lf += lf
    total_lh += lh
    if (lf > 0) {
      printf("%7.2f%% %7d/%-7d %s\n", 100 * lh / lf, lh, lf, rel) | "sort -n"
    }
  }
  next
}
END {
  fflush()
  close("sort -n")
  n = split("parlang parlang-core parlang-driver", names, " ")
  printf "\n%-16s %8s %8s %8s\n", "CRATE", "LINES", "HIT", "PERCENT"
  failed = 0
  failures = ""
  for (i = 1; i <= n; i++) {
    c = names[i]
    lines = crate_lf[c] + 0
    hit = crate_lh[c] + 0
    pct = lines > 0 ? 100 * hit / lines : 0
    printf "%-16s %8d %8d %7.2f%%\n", c, lines, hit, pct
    if (lines == 0 || hit * 100 < min * lines) {
      failures = failures sprintf("  crate %s: %.2f%% < %d%%\n", c, pct, min)
      failed = 1
    }
  }
  wpct = total_lf > 0 ? 100 * total_lh / total_lf : 0
  printf "%-16s %8d %8d %7.2f%%\n", "WORKSPACE", total_lf, total_lh, wpct
  if (total_lf == 0 || total_lh * 100 < min * total_lf) {
    failures = failures sprintf("  workspace: %.2f%% < %d%%\n", wpct, min)
    failed = 1
  }
  if (failed) {
    printf("\ncoverage check FAILED (COVERAGE_MIN=%d%%):\n%s", min, failures) > "/dev/stderr"
    exit 1
  }
  printf "\ncoverage check passed (COVERAGE_MIN=%d%%)\n", min
}
' "$OUT/lcov.info"
