#!/usr/bin/env bash
# Snapshots in a PR must be accepted `.snap` files. Pending ones (`.snap.new`, `.pending-snap`) mean
# someone recorded output without accepting it: the expectation was never decided. Fail on any.
#
# Orphaned `.snap` files (their test is gone or renamed) fail too. `cargo insta test
# --unreferenced=reject` in the test and image jobs also catches them, but only after a run where
# every test passes, which never happens in RED. This check needs no test run, so the test writer can
# run it before committing: each snapshot's name (without its `@suffix` or `-N` counter) must still
# appear as a whole word, as the test function or an explicit snapshot name, in the file its
# `source:` header names.
set -euo pipefail
status=0

pending=$(git ls-files -- '*.snap.new' '*.pending-snap')
if [[ -n "$pending" ]]; then
  echo "::error::Pending snapshots are committed. Accept them (test writer only) or delete them:"
  echo "$pending"
  status=1
fi

orphans=()
while IFS= read -r snap; do
  [[ -n "$snap" ]] || continue
  name=$(basename "$snap" .snap)
  name=${name##*__}
  name=${name%%@*}
  [[ "$name" =~ ^(.+)-[0-9]+$ ]] && name=${BASH_REMATCH[1]}
  source=$(sed -n 's/^source: *//p' "$snap" | head -1)
  if [[ -z "$source" || ! -f "$source" ]] || ! grep -qwF -- "$name" "$source"; then
    orphans+=("$snap")
  fi
done < <(git ls-files -- '*.snap')

if ((${#orphans[@]})); then
  echo "::error::Snapshots whose test is gone or renamed. Delete them (test writer only), or rename them with the test:"
  printf '%s\n' "${orphans[@]}"
  status=1
fi

((status)) || echo "No pending or orphaned snapshots."
exit "$status"
