#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p records
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
runner="$RATTLE_HOME/bin/rattle-run"
echo "Rattle source and proof prelude"
sha256sum contract/src/main.rt contract/proofs/Lib.antt
echo "Running rattle-run --proved --name amm contract"
"$runner" --proved --name amm contract
echo "PASS  Rattle checked the quote and swap clauses and ran the native example."
# Each mutation changes only the implementation. Treat errors in running the
# compiler, parsing, or type-checking as failures of this test.
negative() {
  local name="$1" change="$2" target="$3"
  mkdir -p "$tmp/$name/src"
  cp -r contract/proofs "$tmp/$name/"
  sed "$change" contract/src/main.rt > "$tmp/$name/src/main.rt"
  ! cmp -s contract/src/main.rt "$tmp/$name/src/main.rt" || exit 1
  if "$runner" --proved "$tmp/$name" >"$tmp/$name.log" 2>&1; then
    echo "FAIL  Negative control accepted: $name" >&2
    exit 1
  fi
  sed "s|$tmp/||g" "$tmp/$name.log" >"records/$name.log"
  grep -Fq "\`$target\` has goals that its tactic doesn't prove" "records/$name.log" || {
    head -20 "records/$name.log" >&2; exit 1; }
  echo "PASS  Rattle rejected $name for a failed proof obligation in $target."
}
negative amm_round_up 's|let q = numerator / denominator;|let q = (numerator + denominator - 1) / denominator;|' quote
negative amm_ignore_minimum 's|if q < minimum { 0 } else { q }|if q < minimum { q } else { q }|' swap
