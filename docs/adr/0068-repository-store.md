# 0068. Repository stores

Status: accepted. Spec §5 (snapshots). Builds on ADR 0025, ADR 0064 to ADR 0067.
Fifth part of milestone C10 ("snapshots v2") of the clustering plan, and the first step towards `s3`, `gcs` and
`azure` repositories.

## Context

Every snapshot function took a directory and used the file system directly. An object store has no directories,
no rename and no modification time you can set, so a cloud repository needs the snapshot layout to reach its files
in a way both can serve.

## Decision

- **`snapshot::store::Store`** is a flat space of `/`-separated keys, as an object store has: `read`, `write`
  (whole, so a reader sees the old object or the new one), `touch`, `size`, `remove`, `list` (every object under a
  prefix, with its size and last change), `children` (the names under a prefix that more keys continue, as S3's
  common prefixes) and `remove_all` (never the whole store). `location` names it in messages.
- **`FsStore`** is an `fs` repository's directory. A key maps to a file; every part of a key must be a plain name,
  so no key leaves the directory. `write` writes a temporary file and renames it, `touch` sets the modification
  time. The temporary file has a random name, because nodes share the directory and may write one key at the same time: the last
  one wins. `_cleanup` removes those that a crash left among the chunks.
- The snapshot layout, its chunks, `_cleanup`, `_verify`, global state and the single-node import reach a repository
  only through `Store`. `Repositories::get` gives the store of a repository.
- A store that cannot set a modification time implements `touch` another way, such as an object store's copy onto
  itself, which also renews the time.
- Nothing changes on disk or in the API: an `fs` repository's files are where they were.

## Consequences

- An object store is one more `Store`, with no change to how snapshots are laid out.
