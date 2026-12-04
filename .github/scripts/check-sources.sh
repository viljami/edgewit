#!/usr/bin/env bash
# Every crate in Cargo.lock, tests and dev-dependencies included, must come from crates.io.
# Test code is never released, but it runs in CI and on developer machines (supply chain). Human-owned.
set -euo pipefail
cd "$(dirname "$0")/../.."
if grep -E '^source = ' Cargo.lock | grep -v '"registry+https://github.com/rust-lang/crates.io-index"'; then
  echo "::error::Cargo.lock has crates from sources other than crates.io (above)."
  exit 1
fi
echo "All crates come from crates.io."
