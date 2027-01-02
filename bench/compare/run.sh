#!/bin/sh
# The whole comparison (docs/benchmarks.md): each server in turn with the machine to itself, in several rounds, and a
# table of the medians. What each round measured is beside it, as Markdown and as CSV.
#
#   EDGEWIT_IMAGE=ghcr.io/viljami/edgewit:latest bench/compare/run.sh
#
# READINGS=2592000 loads that many generated sensor readings (30 days of 20 sensors) in place of the web server logs, and
# sends the searches of a dashboard. ROUNDS (3), SERVERS, OUT (bench/compare/out), SETTLE (30 seconds) and ARGS (more
# flags of `edgewit-bench compare`) change it too.
set -eu
here="$(dirname "$0")"
out="${OUT:-$here/out}"
servers="${SERVERS:-edgewit opensearch elasticsearch quickwit}"
compose() { docker compose -f "$here/docker-compose.yaml" "$@"; }
trap 'compose down -v >/dev/null 2>&1' EXIT

url() {
  case "$1" in
    edgewit) echo http://localhost:9200/ ;;
    opensearch) echo http://localhost:9201/ ;;
    quickwit) echo http://localhost:9202/health/readyz ;;
    elasticsearch) echo http://localhost:9203/ ;;
    *) echo "no server $1" >&2 && exit 1 ;;
  esac
}

if [ -n "${READINGS:-}" ]; then
  documents="--readings $READINGS"
else
  documents="--data $("$here/fetch.sh")"
fi
mkdir -p "$out"
cargo build --release -p edgewit-bench
bench="${CARGO_TARGET_DIR:-target}/release/edgewit-bench"
for round in $(seq "${ROUNDS:-3}"); do
  for server in $servers; do
    url="$(url "$server")"
    compose down -v >/dev/null 2>&1
    compose up -d "$server"
    until curl -fs "$url" >/dev/null; do sleep 1; done
    # Idle memory is that of a server that has settled.
    sleep "${SETTLE:-30}"
    others=""
    for other in edgewit opensearch quickwit elasticsearch; do
      [ "$other" = "$server" ] || others="$others --$other none"
    done
    # shellcheck disable=SC2086
    "$bench" compare $documents --load 1,4,16 $others "--$server-container" "compare-$server" \
      --out "$out/$server-$round.md" ${ARGS:-}
  done
done
for server in $servers; do
  for round in $(seq "${ROUNDS:-3}"); do echo "$out/$server-$round.csv"; done
done | xargs "$bench" medians | tee "$out/medians.md"
