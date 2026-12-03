#!/usr/bin/env bash
# Print the compressed size (bytes) of a local docker image: `docker save | gzip`.
# Base and PR images are measured the same way, so the numbers are comparable. Human-owned.
set -euo pipefail
docker save "$1" | gzip -c | wc -c
