# 0468: Copies that spare the cluster

- Date: 2026-12-29
- Changes: [ADR 0024](0024-shard-balance-and-replica-reads.md), [ADR 0052](0052-catch-up-recovery.md), [ADR 0133](0133-settings-that-protect-a-cluster.md)

## Context

A node that joins, or comes back after a long time, needs whole copies of its shards. Two things went wrong with large ones:

- **Writes to a shard waited until its copy was sent.** No write may be missing from a copy that counts as in sync, and holding writes back was the simplest way.
- **Every shard was copied at once,** each read into memory whole by the node with its primary.

`indices.recovery.max_bytes_per_sec` was refused (ADR 0133), because a slower copy would have made the writes wait longer.

## Decision

- **A copy is sent in rounds.** The first round sends what the replica lacks, and writes go on. The next one sends what they changed meanwhile, found as ADR 0052 finds it, and
  so on. Once what is left fits in one part of 8 MB, writes wait for that part, and the replica counts as in sync. After five rounds the writes wait anyway, so a
  copy ends also under writes that are faster than it.
- **A replica never seems to hold more than it does,** because a copy refuses a write that would leave a gap (ADR 0128). A write that arrives between two rounds is refused, and the next
  round brings it. During a round the primary does not send it.
- **A node sends two large shards at a time, and takes two,** OpenSearch's defaults: `cluster.routing.allocation.node_concurrent_outgoing_recoveries` and
  `node_concurrent_incoming_recoveries`, or `node_concurrent_recoveries` for both. A shard of up to 8 MB on disk does not wait: it is one request.
- **A node sends at most 40 MB a second,** OpenSearch's default of `indices.recovery.max_bytes_per_sec`, over all its large copies together. `0` and `-1` lift the limit. The part
  that writes wait for is sent at full speed.
- **The node that takes the copies decides if it has room.** Primaries on several nodes do not know of each other's copies. It answers 429 to the first question, before the
  primary has read anything, and is asked again after a second. A copy that gets no part for a minute leaves its place.
- **Nodes of the release before** get and send copies as they did: the new field of the message is optional, and a node that does not know it is never told to wait.

## Left out

- `node_initial_primaries_recoveries` and `node_initial_replicas_recoveries`: a node opens its own shards itself, and the replicas of a new index are empty.
- `cluster_concurrent_recoveries`, `indices.recovery.max_concurrent_file_chunks`, `chunk_size`, and the timeouts and pauses of `indices.recovery.*`: a copy here has no files, and one
  part at a time.
- `_cluster/allocation/explain` does not say `throttling`: a copy that waits has its node already, and `_cat/shards` shows it as `INITIALIZING`.

## Consequences

- A shard of 10 GB takes more than four minutes to copy by default. Raise the limit where the network and the disks can take it.
- While a large shard is copied, the primary still holds it in memory whole. Two at a time is now the most.
