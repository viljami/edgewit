#!/bin/bash
# bash, not sh: dash drops environment variables whose names are not shell identifiers, such as the OpenSearch
# image's `cluster.name` or `plugins.security.disabled` (ADR 0019), and bash passes them on.
set -e

# `docker run IMAGE --flag` is shorthand for `docker run IMAGE edgewit --flag`.
if [ "${1#-}" != "$1" ]; then
  set -- edgewit "$@"
fi

# Started as root: make sure the data dir is writable, then drop privileges.
if [ "$(id -u)" = "0" ]; then
  data_dir="${EDGEWIT_DATA_DIR:-/data}"
  mkdir -p "$data_dir"
  chown edgewit:edgewit "$data_dir"
  exec setpriv --reuid=edgewit --regid=edgewit --init-groups -- "$@"
fi

exec "$@"
