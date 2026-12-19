#!/bin/sh
# Runs offline using the Z3 command-line executable.
set -eu
cd "$(dirname "$0")"
solver=${Z3:-z3}
"$solver" --version
output=$("$solver" -smt2 quote.smt2) || { printf '%s\n' "$output" >&2; exit 1; }
printf '%s\n' "$output"
# Refuse a timeout, unknown result, missing query, or unexpected verdict.
printf '%s\n' "$output" | awk '
  /^(unsat|sat|unknown)$/ {
    ++n
    if ((n <= 8 && $0 != "unsat") || (n == 9 && $0 != "sat")) bad = 1
  }
  END { if (n != 9 || bad) exit 1 }
' || { echo "FAIL: expected eight unsat results followed by one sat." >&2; exit 1; }
echo "PASS  Eight universal claims checked. Rounding-up counterexample confirmed."
