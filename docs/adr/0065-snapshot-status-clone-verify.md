# 0065. Snapshot status, clone and repository verification

Status: accepted. Spec §5 (snapshots). Builds on ADR 0025 (`fs` snapshots) and ADR 0064 (incremental snapshots).
Second part of milestone C10 ("snapshots v2") of the clustering plan.

## Context

Backup tools and runbooks call three more snapshot APIs that Edgewit lacked. `_status` shows what a snapshot holds
and what it added. `_clone` copies part of a snapshot. `_verify` checks that every node can use a repository
before a snapshot depends on it.

## Decision

- **Shard lists describe themselves.** `<shard>.blobs.json` holds the chunk list plus what the snapshot added to
  the repository (`incremental`), what the chunks hold in all (`total`), each as `file_count` and
  `size_in_bytes`, and the time the shard took. A 3.24.0 list (a plain array) still reads, with `incremental`
  taken as `total`. An older `<shard>.json` counts as one file.
- **`GET /_snapshot/{repository}/{snapshot}/_status`** answers OpenSearch's `SnapshotStatus` for each named
  snapshot. That is `shards_stats` and `stats` for the snapshot, for each index, and for each shard, whose stage is
  `DONE`, or `FAILURE` when its shard was not written. Snapshots end before their answer comes, so
  `GET /_snapshot/_status` and `GET /_snapshot/{repository}/_status`, which list running snapshots, list none.
  The security action is `cluster:admin/snapshot/status`.
- **`PUT /_snapshot/{repository}/{snapshot}/_clone/{target}`** with `indices` (patterns) writes a new snapshot of
  the matching indices. It copies their shard lists, so both snapshots share the same chunks and no document is
  copied. A taken or invalid target name is a 400 `invalid_snapshot_name_exception`, and a body without
  `indices` is a 400. The security action is `cluster:admin/snapshot/clone`.
- **`POST /_snapshot/{repository}/_verify`** has each node write a file into the repository, read it back and
  remove it. The answer is `nodes`, each node's id with its `name`. In a cluster every live node checks, since the
  directory must be shared (a new `Kind::Verify` route). The first node that cannot answers a 500
  `repository_verification_exception` for all. The security action is `cluster:admin/repository/verify`.
- `_clone` and `_status` run on the node asked, since every node sees the repository.

## Consequences

- An operator sees how much each snapshot added, and can keep part of a snapshot under a new name for free.
- Running snapshots still cannot be listed; that comes with background snapshots.
