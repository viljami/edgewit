#!/bin/sh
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
