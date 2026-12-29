# 0469: Repositories that keep to their settings

- Date: 2026-12-29
- Changes: [ADR 0025](0025-reindex-snapshots-and-joining.md), [ADR 0064](0064-incremental-snapshots.md)

## Context

Edgewit kept every setting of a snapshot repository and read only its place. So a repository with `readonly: true` was written into. OpenSearch's documentation gives this setting for two clusters
that share a repository: one takes the snapshots, the other only restores. In Edgewit a snapshot policy of the second cluster could have deleted the snapshots of the first.

Snapshots also ran as fast as they could, and writes to a shard waited until all of it was stored.

## Decision

- **`readonly: true` is obeyed.** Taking, cloning and deleting a snapshot and `_cleanup` are a 500 with OpenSearch's words. `_verify` writes no test file. A node that starts
  does not write down the end of snapshots it left running there. The directory of an `fs` repository is not made; if it is missing, the repository is refused, unless `verify=false`.
- **`max_snapshot_bytes_per_sec` (40mb) and `max_restore_bytes_per_sec` (no limit)** hold for each node and each repository, as in OpenSearch. Only chunks that the repository
  lacks are written, so only they count.
- **Writes no longer wait for a snapshot.** They wait while a shard's documents are read into memory, which they were before too, and not while these are stored. Without this, a limit on the speed would
  have made writes wait longer.
- **`chunk_size`** makes the chunks of new snapshots smaller. They hold 8 MB at most without it. A document is never split.
- **Values that OpenSearch refuses are refused,** also those of `compress`, `cache_repository_data`, `support_url_repo` and `remote_store_index_shallow_copy`, which change nothing here. Any other name is kept
  and shown, as OpenSearch does.

## Left out

- `compress` compresses only the descriptions of snapshots in OpenSearch. Edgewit's are small, and stay as they are.
- `indices.recovery.max_bytes_per_sec` limits restores too in OpenSearch. Here it limits copies between nodes only.
- A search of a snapshot that is not restored (ADR 0143) reads at full speed.
- OpenSearch registers a read-only repository whose directory is missing although it answers with an error. Edgewit does not register it.

## Consequences

- This is a breaking change: a request that was accepted is refused.
- A first snapshot of 100 GB on one node takes 43 minutes or more by default. Set `max_snapshot_bytes_per_sec` higher, or `0`, where the network and the disks can take it.
- The tests compare with answers read from OpenSearch 3.10.1 by hand where a repository has to exist: the server that CI compares with has no `path.repo`. The refused values are compared in CI.
