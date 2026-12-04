#!/usr/bin/env bash
# Snapshots in a PR must be accepted `.snap` files. Pending ones (`.snap.new`, `.pending-snap`) mean
# someone recorded output without accepting it: the expectation was never decided. Fail on any.
# Orphaned `.snap` files (their test is gone or renamed) are caught by `cargo insta test
# --unreferenced=reject` in the test and image jobs.
set -euo pipefail
pending=$(git ls-files -- '*.snap.new' '*.pending-snap')
if [[ -n "$pending" ]]; then
  echo "::error::Pending snapshots are committed. Accept them (test writer only) or delete them:"
  echo "$pending"
  exit 1
fi
echo "No pending snapshots."
