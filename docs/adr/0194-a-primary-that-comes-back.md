# 0194. A primary that comes back before it is missed

Status: accepted. Spec §5 (cluster mode). Builds on ADR 0052 (catch-up recovery) and ADR 0128 (replicas after a failover).

## Context

A primary writes a record to its own WAL, then sends it to its replicas, and acknowledges it once every replica in sync has
it. A node counts as gone after 5 seconds of silence. A primary that was killed between the two steps and started again
within those 5 seconds was still the primary, and its replica was still in sync, without the last write. Nobody was told
that the write had succeeded, but the two copies answered searches differently.

The next write to the shard repairs this: the replica refuses a record that would leave a gap, is marked stale and is
caught up. A shard that gets no more writes stayed that way. The fault tests of ADR 0108 found it: three documents of 67.

The same happens without a restart, when a primary reaches neither a replica nor the cluster manager: the write fails, the
replica stays in sync, and the primary keeps the record.

In OpenSearch a node that restarts leaves the cluster at once, and its primary starts in a new term, after which the
replicas are brought in line.

## Decision

- **A primary asks its in-sync replicas where they end,** while no write reaches the shard: once in every primary term after
  its process started, and again after a write it could not finish. It sends them a write without records, which every
  release answers with the next `_seq_no`.
- **A replica that ends elsewhere, or does not answer, is marked stale.** It then gets what it lacks as any other replica
  does (ADR 0052).

## Consequences

- Copies that count as in sync hold the same documents a moment after a restart, also when nobody writes to the shard.
- The write that nobody acknowledged is kept, as OpenSearch keeps it. A failed write may still have happened.
- Each primary with a replica costs one small message per replica after a start. Nothing changes on the write path, on disk
  or between nodes, so it works in a cluster with older nodes.
