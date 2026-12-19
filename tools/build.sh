#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$PWD/node_modules/.bin:$PATH"
mkdir -p records dist
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
"$RATTLE_HOME/bin/rattle-run" --proved contract
echo 'Rattle proof and native run passed.'
mkdir -p "$work/negative/src"
cp -R contract/proofs "$work/negative/"
sed 's/supply <= 2099900000000000/supply <= 2100000000000000/' contract/src/main.rt > "$work/negative/src/main.rt"
if "$RATTLE_HOME/bin/rattle-run" --proved "$work/negative" >records/negative.log 2>&1; then
  echo "Unexpected success for negative control" >&2
  exit 1
fi
grep -q 'goal returns' records/negative.log
echo 'Negative control rejected.'
"$RATTLE_WASM_HOME/bin/rattle-wasm-build" contract/src/main.rt "$work/module.wasm"
node "$RATTLE_WASM_HOME/host/node.mjs" "$work/module.wasm"
wasm2wat "$work/module.wasm" > "$work/module.wat"
python3 tools/link.py "$work/module.wat"
wat2wasm dist/token.wat -o "$work/linked.wasm"
wasm-opt --enable-bulk-memory -Oz "$work/linked.wasm" -o dist/rt21.wasm
wasm-validate dist/rt21.wasm
node -e "const fs=require('fs');fs.writeFileSync('dist/rt21.wasm.gz',require('zlib').gzipSync(fs.readFileSync('dist/rt21.wasm'),{level:9}))"
(cd dist && sha256sum rt21.wasm rt21.wasm.gz abi.json > SHA256SUMS && cat SHA256SUMS)
