#!/usr/bin/env bash
# Rebuild the browser compiler in web/compiler after changing crates/.
# Needs the wasm32-unknown-unknown target and the pinned wasm-bindgen CLI.
set -euo pipefail
cd "$(dirname "$0")/.."
want=$(sed -n 's/^wasm-bindgen = "=\(.*\)"$/\1/p' Cargo.toml)
have=$(wasm-bindgen --version | cut -d' ' -f2)
if [ "$want" != "$have" ]; then
  echo "Need wasm-bindgen $want, found $have: cargo install wasm-bindgen-cli --locked --version $want" >&2
  exit 1
fi
# Keep this machine's paths out of the published file.
commit=$(rustc -vV | sed -n 's/^commit-hash: //p')
export RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$(rustc --print sysroot)/lib/rustlib/src/rust=/rustc/$commit --remap-path-prefix=$PWD=."
cargo build --release --locked --target wasm32-unknown-unknown -p rattle-alkanes-wasm
wasm-bindgen --target web --no-typescript --out-dir web/compiler \
  target/wasm32-unknown-unknown/release/rattle_alkanes_wasm.wasm
if LC_ALL=C grep -aqF "$HOME" web/compiler/rattle_alkanes_wasm_bg.wasm; then
  echo "The browser compiler still contains a local path" >&2
  exit 1
fi
wc -c web/compiler/rattle_alkanes_wasm_bg.wasm
