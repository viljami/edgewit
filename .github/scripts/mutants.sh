#!/usr/bin/env bash
# Breaks the code in small ways with `cargo mutants` and lists the breaks no test notices (docs/workflow.md "Mutants").
#   mutants.sh branch <base>          the code this branch changed (make mutants)
#   mutants.sh files <file>...        whole source files (make mutants FILES="...")
#   mutants.sh night <scope> <part> <parts> <night> <output directory>
#                                     one job of the nightly run (mutants.yml)
# The scopes differ in the tests that a mutant is tested with, because `edgewit`'s cluster suite alone takes minutes:
#   libs     every crate but `edgewit`, with the crate's own tests
#   api      `edgewit` without src/cluster, with every test but the cluster suite
#   cluster  src/cluster, with every test of `edgewit`
set -euo pipefail

mutants() {
  local scope=$1 tests=()
  shift
  if [ "$scope" = api ]; then
    # Every test target but `cluster`: cargo has globs for them, and none that excludes a name.
    tests=(-- --lib --bins --test '[!c]*' --test 'c[!l]*' --test 'cluster_*')
  fi
  cargo mutants "$@" "${tests[@]}"
}

scope_of() {
  case $1 in
    crates/edgewit/src/cluster.rs | crates/edgewit/src/cluster/*) echo cluster ;;
    crates/edgewit/*) echo api ;;
    *) echo libs ;;
  esac
}

# Tests the files named on stdin, each scope with its own tests; the arguments go to `cargo mutants`.
files() {
  local file scope failed=0
  declare -A selected=()
  while read -r file; do
    # `cargo mutants` finds nothing to break in a file it does not know, and calls that a success.
    [ -f "$file" ] || { echo "no such file: $file" >&2; return 66; }
    selected[$(scope_of "$file")]+=" --file $file"
  done
  for scope in libs api cluster; do
    [ -n "${selected[$scope]:-}" ] || continue
    # shellcheck disable=SC2086 # paths of source files hold no spaces
    mutants "$scope" --output "target/mutants/$scope" ${selected[$scope]} "$@" || failed=$?
  done
  return "$failed"
}

# One pass of a nightly job, stopped when its time is up. The random order makes each night leave out other mutants.
pass() {
  local scope=$1 out=$2 time=$3 status=0
  shift 3
  # `timeout` runs programs, not functions, so it runs this script. Without `--kill-after`: Ubuntu 26.04's `timeout`
  # (uutils) then answers 137 instead of 124 even when the program stopped at the first signal.
  timeout --signal INT "$time" "$0" pass "$scope" \
    --shuffle --sharding round-robin --output "$out" "$@" || status=$?
  case $status in
    0 | 2 | 3) ;; # all caught, some missed, some timed out
    124) echo "$out: out of time" ;;
    *) return "$status" ;;
  esac
}

# First the code merged in the last day, then this night's share of all of it.
night() {
  local scope=$1 part=$2 parts=$3 night=$4 out=$5 nights=28 base select
  case $scope in
    libs) select=(--exclude 'crates/edgewit/**') ;;
    api) select=(--package edgewit --exclude '**/src/cluster.rs' --exclude '**/src/cluster/**') ;;
    cluster) select=(--package edgewit --file '**/src/cluster.rs' --file '**/src/cluster/**') ;;
    *) echo "unknown scope: $scope" >&2; return 64 ;;
  esac
  mkdir -p "$out/changed" "$out/share"
  base=$(git rev-list -1 --before='25 hours ago' HEAD)
  git diff "$base" HEAD -- crates >"$out/day.diff"
  if [ -s "$out/day.diff" ]; then
    pass "$scope" "$out/changed" "${CHANGED_TIME:-100m}" "${select[@]}" --in-diff "$out/day.diff" --shard "$part/$parts"
  fi
  rm "$out/day.diff"
  pass "$scope" "$out/share" "${SHARE_TIME:-140m}" "${select[@]}" \
    --shard "$((night % nights * parts + part))/$((nights * parts))"
}

command=$1
shift
case $command in
  branch)
    mkdir -p target/mutants
    git diff "$1..." -- crates >target/mutants/branch.diff
    git diff --name-only --diff-filter=d "$1..." -- 'crates/*/src/*.rs' | files --in-diff target/mutants/branch.diff
    ;;
  files)
    mkdir -p target/mutants
    printf '%s\n' "$@" | files
    ;;
  night) night "$@" ;;
  pass) mutants "$@" ;;
  *) echo "unknown command: $command" >&2; exit 64 ;;
esac
