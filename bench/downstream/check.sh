#!/usr/bin/env bash
# Run the downstream tests on flate2 with each engine.
# Pass engine names to choose others: check.sh zlib-rs
set -euo pipefail
cd "$(dirname "$0")"
(cd .. && python3 -c 'from bench import fetch_flate2; fetch_flate2()')
[[ $# -gt 0 ]] || set -- ferroflate miniz
for engine in "$@"; do
  echo "== $engine"
  cargo test --locked --features "$engine" -- --nocapture
done
