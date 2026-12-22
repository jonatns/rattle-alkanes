#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$PWD/../node_modules/.bin:$PATH"
mkdir -p dist
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
"$RATTLE_WASM_HOME/bin/rattle-wasm-build" contract/src/main.rt "$tmp/module.wasm"
node "$RATTLE_WASM_HOME/host/node.mjs" "$tmp/module.wasm"
wasm2wat "$tmp/module.wasm" -o "$tmp/module.wat"
python3 tools/link.py "$tmp/module.wat"
wat2wasm dist/amm.wat -o "$tmp/linked.wasm"
wasm-opt --enable-bulk-memory -Oz "$tmp/linked.wasm" -o dist/amm.wasm
wasm-validate dist/amm.wasm
node -e "const fs=require('fs');fs.writeFileSync('dist/amm.wasm.gz',require('zlib').gzipSync(fs.readFileSync('dist/amm.wasm'),{level:9}))"
(cd dist && sha256sum amm.wasm amm.wasm.gz abi.json > SHA256SUMS && cat SHA256SUMS)
wc -c dist/amm.wasm dist/amm.wasm.gz
