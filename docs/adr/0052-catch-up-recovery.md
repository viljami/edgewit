# 0052. Catch-up recovery: a replica gets only the operations it missed

Status: accepted. Spec §5 (cluster mode). Builds on ADR 0023 (recovery) and ADR 0051 (delayed allocation). Part 2 of
milestone C6 ("survive a reboot") of the clustering plan.

## Context

With ADR 0051 a node that reboots keeps its replicas, but each was still copied whole when it came back: every
document of the shard over the network and onto its disk, for a gap of a few seconds of writes. OpenSearch recovers
such a copy from the operations it missed (operation-based peer recovery, kept by soft deletes and retention
leases), and copies files only when that history is gone.

Edgewit's index already holds each document with the `_seq_no` of its last write, so the documents a copy lacks are
those written at or after its checkpoint. What the index cannot show is a delete. And a copy only knows its
checkpoint if it holds every operation below it.

## Decision

- **A copy's checkpoint is its next `_seq_no`.** A replica now refuses replicated records that would leave a gap
  (a send it missed), so it holds every operation below its next `_seq_no`; the primary marks an in-sync replica
  that refuses stale, as it does for any failed send. Each copy also keeps the primary term its documents came from:
  set by a whole copy and by each replicated write.
- **Deletes are kept.** Each shard keeps its delete records, from some `_seq_no` on, in `history.json` beside its
  WAL, saved at each commit, so they survive a restart; deletes still in the WAL are added again when the shard
  opens. At most 10,000 are kept; older ones are forgotten and the kept range starts after them. A copy replaced
  whole starts its range at its new next `_seq_no`.
- **Recovery tries a catch-up first.** Before copying a shard to a replica that is not in sync, the primary asks the
  replica for its checkpoint (`/_cluster_internal/recover/checkpoint`). When the replica's term is the shard's
  current term and the primary still keeps every delete since the checkpoint, the primary sends, while no write
  reaches the shard, each document last written since and each delete since, in `_seq_no` order and in parts of at
  most 8 MB (`/_cluster_internal/recover/catch_up`), then reports the replica in sync as before. Otherwise, or when
  anything fails, it copies the shard whole (ADR 0023). A node of an older version answers 404 to the checkpoint
  and is copied whole.
- **Version gate.** 3.12.0 names two builds (sidecar plugins and delayed allocation were both released as 3.12.0),
  so the manager proposes ADR 0051's `LiveAt` and `Tick` only once every member runs 3.13.0 or later.

## Consequences

- A replica that was away while its primary stayed sends and writes only what changed: after a short reboot that
  is usually a few documents instead of the whole shard.
- A copy whose primary changed while it was away (the primary's own node left, or a failover) is of another term
  and is still copied whole: Edgewit cannot roll back operations an old primary sent but never acknowledged, so it
  takes no history across terms. OpenSearch rolls back to the global checkpoint instead.
- A new replica that received every write since its index was created is caught up with nothing to send.
- **Divergences:** the delete history is bounded by count, not by OpenSearch's 12-hour retention lease period
  (`index.soft_deletes.retention_lease.period` is not accepted); there are no retention leases, so a replica further
  behind than the kept deletes is copied whole. How a copy was recovered is not reported yet (`_recovery` is part 3).
