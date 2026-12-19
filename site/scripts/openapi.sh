#!/bin/sh
# Writes site/openapi/edgewit.json: the OpenAPI document the Edgewit server generates from its own routes
# (GET /_edgewit/openapi.json, ADR 0004). Run from anywhere; builds the server unless SERVER_BIN is set.
# (Not EDGEWIT_*: the server refuses environment variables it does not know.)
set -eu

site_dir=$(cd "$(dirname "$0")/.." && pwd)
repo_dir=$(cd "$site_dir/.." && pwd)
port=${OPENAPI_PORT:-19299}

if [ -z "${SERVER_BIN:-}" ]; then
  cargo build --quiet --locked -p edgewit --manifest-path "$repo_dir/Cargo.toml"
  SERVER_BIN="$repo_dir/target/debug/edgewit"
fi

data_dir=$(mktemp -d)
DISABLE_SECURITY_PLUGIN=true EDGEWIT_DATA_DIR="$data_dir" EDGEWIT_BIND="127.0.0.1:$port" EDGEWIT_LOG__LEVEL=warn "$SERVER_BIN" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; rm -rf "$data_dir"' EXIT

tries=0
until curl -fsS "http://127.0.0.1:$port/_edgewit/openapi.json?pretty" -o "$site_dir/openapi/edgewit.json" 2>/dev/null; do
  tries=$((tries + 1))
  if [ "$tries" -gt 100 ]; then
    echo "openapi.sh: the server did not answer on port $port" >&2
    exit 1
  fi
  sleep 0.1
done
echo "wrote $site_dir/openapi/edgewit.json"
