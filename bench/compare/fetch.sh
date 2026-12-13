#!/bin/sh
# Downloads OpenSearch Benchmark's http_logs corpus file (default: documents-181998, 2.7M documents, 13 MB
# compressed, 364 MB unpacked) into bench/compare/data and unpacks it.
# Bigger files: documents-191998 (9.7M), documents-211998 (17.6M).
set -eu
file="${1:-documents-181998}"
dir="$(dirname "$0")/data"
mkdir -p "$dir"
if [ ! -f "$dir/$file.json" ]; then
  curl -fL -o "$dir/$file.json.bz2" \
    "https://opensearch-benchmark-workloads.s3.amazonaws.com/corpora/http_logs/$file.json.bz2"
  bunzip2 -f "$dir/$file.json.bz2"
fi
echo "$dir/$file.json"
