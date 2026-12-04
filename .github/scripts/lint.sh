#!/usr/bin/env bash
# Static quality gate. Used by CI and by `make lint`. Human-owned.
set -euo pipefail
cd "$(dirname "$0")/../.."

MAX_LINES=500
status=0

cargo fmt --all --check

# Flags are passed explicitly so that lint settings in Cargo.toml cannot weaken the gate.
cargo clippy --workspace --all-targets --all-features --locked -- \
  -D warnings -W clippy::pedantic -F unsafe_code

while IFS= read -r file; do
  lines=$(wc -l <"$file")
  if [ "$lines" -gt "$MAX_LINES" ]; then
    echo "::error file=$file::$lines lines (max $MAX_LINES). Split the module."
    status=1
  fi
done < <(git ls-files '*.rs')

# Snapshots are accepted locally and committed as .snap files; pending ones must not be committed.
if git ls-files | grep -E '\.(snap\.new|pending-snap)$'; then
  echo "::error::Pending insta snapshots committed (above). Record and review them as docs/testing.md describes."
  status=1
fi

# Lint suppressions need a human decision, not an agent's.
if git grep -nE '(allow|expect)\((clippy::|unsafe_code|warnings)' -- '*.rs'; then
  echo "::error::Lint suppressions found (above). Fix the code instead, or ask a human to change the policy."
  status=1
fi

exit "$status"
