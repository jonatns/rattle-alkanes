#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
PATH="$PWD/../amm/node_modules/.bin:$PATH"
export PATH
mkdir -p dist
tmp=$(mktemp -d "$PWD/dist/.build.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
python3 - "$tmp" <<'PY'
import json, sys
from pathlib import Path
target = Path(sys.argv[1])
abi = json.loads(Path('contract/alkane.json').read_text())
raw = json.dumps(abi, separators=(',', ':')).encode()
assert len(raw) <= 1024
data = len(raw).to_bytes(4,'little') + raw
segment = '(data (i32.const 1020) "' + ''.join('\\%02x' % v for v in data) + '")'
source = Path('contract/amm_v2.wat').read_text()
assert source.count(';; ABI_DATA') == 1
(target/'linked.wat').write_text(source.replace(';; ABI_DATA', segment))
(target/'abi.json').write_text(json.dumps(abi, indent=2) + '\n')
PY
wat2wasm "$tmp/linked.wat" -o "$tmp/raw.wasm"
wasm-opt --enable-bulk-memory -Oz "$tmp/raw.wasm" -o "$tmp/amm_v2.wasm"
wasm-validate "$tmp/amm_v2.wasm"
(
  cd "$tmp"
  node -e "const fs=require('node:fs'); fs.writeFileSync('amm_v2.wasm.gz',require('node:zlib').gzipSync(fs.readFileSync('amm_v2.wasm'),{level:9}))"
  shasum -a 256 amm_v2.wasm amm_v2.wasm.gz abi.json > SHA256SUMS
  shasum -a 256 -c SHA256SUMS
  wc -c amm_v2.wasm amm_v2.wasm.gz
)
mv "$tmp"/amm_v2.wasm "$tmp"/amm_v2.wasm.gz "$tmp"/abi.json "$tmp"/SHA256SUMS dist/
