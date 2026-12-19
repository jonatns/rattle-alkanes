#!/bin/sh
set -eu
cd "$(dirname "$0")"
check() {
  output=$(z3 "$1") || { printf '%s\n' "$output" >&2; exit 1; }
  printf '%s\n' "$output" | awk -v theorems="$2" -v controls="$3" '
    NR % 2 == 1 { name=$0; next }
    {
      wanted=(++n <= theorems ? "unsat" : "sat")
      print name, "=>", $0
      if ($0 != wanted || (wanted == "sat") != (name ~ /^control:/)) failed=1
    }
    END {
      if (failed || NR != 2*(theorems+controls)) exit 1
      print "PASS", theorems, "unsat,", controls, "sat"
    }'
}
check amm_v2.smt2 19 3
check limbs.smt2 15 0
