# 0064. Incremental snapshots

Status: accepted. Spec §5 (snapshots). Builds on ADR 0025 (`fs` snapshots). First part of milestone C10
("snapshots v2") of the clustering plan.

## Context

An Edgewit snapshot was a full copy: every shard's documents written again as JSON lines, however little had
changed since the last one. OpenSearch snapshots are incremental: a snapshot writes only the segment files the
repository does not hold yet. Nightly backups of a large, mostly unchanged index cost a full copy each night.

## Decision

- **Shared chunks.** A shard's documents are cut into chunks stored once per repository, in
  `<location>/_blobs/<sha256>.json`, named by the hash of their content. A snapshot's shard is
  `<shard>.blobs.json`, the list of its chunks in order. A chunk is written only when the repository does not
  hold it yet. Snapshot names cannot start with `_`, so `_blobs` never clashes with one.
- **Content-defined boundaries.** A chunk ends after a document line whose 64-bit FNV-1a hash has its ten low
  bits clear (about 1,024 documents), or once it reaches 8 MiB. A changed, added or deleted document changes
  only the chunk that holds it. The chunks before and after keep their boundaries and hashes, so the next
  snapshot rewrites only a few chunks.
- **Removal.** Deleting a snapshot removes its directory, then every chunk that no snapshot lists, complete or
  not. `POST /_snapshot/{repository}/_cleanup` does the same on demand and answers OpenSearch's
  `{"results": {"deleted_bytes", "deleted_blobs"}}`; any node runs it, since the directory is shared. A chunk
  written or reused within the last hour is kept: a snapshot being taken may list it once its shard is done, and
  reuse refreshes a chunk's modification time. The security action is `cluster:admin/repository/_cleanup`.
- **Damaged chunks.** Restore checks each chunk against the hash that names it. A chunk that was cut or changed is
  an error naming the chunk, never an index with fewer documents: a chunk cut at the end of a line would still
  parse. A new snapshot shares a chunk only if the stored one has the full length, and else writes it again.
- **Older snapshots** keep their `<shard>.json` files and are read as before, so restore works across the change.

## Consequences

- A snapshot after a small change writes a few chunks per changed shard instead of every document.
- Restore reads the chunks in order and indexes them as before (ADR 0025).
- Chunks of an interrupted snapshot whose directory remains stay until that directory is removed.
