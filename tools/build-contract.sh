#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
  token|amm) cargo run --locked --quiet -p rattle-alkanes-cli --bin ra -- build "contracts/$1" ;;
  *) echo "Usage: $0 token|amm" >&2; exit 2 ;;
esac
