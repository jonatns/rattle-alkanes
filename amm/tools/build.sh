#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p records
bash tools/prove.sh 2>&1 | tee records/proof.log
bash tools/compile.sh 2>&1 | tee records/build.log
