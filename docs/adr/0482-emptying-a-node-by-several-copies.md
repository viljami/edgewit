# 0482: A node is emptied by several copies at once

- Date: 2026-12-29
- Changes: [ADR 0055](0055-move-copies-off-full-disks.md), [ADR 0057](0057-allocation-filters.md),
  [ADR 0405](0405-nodes-drained-for-a-deployment.md), [ADR 0468](0468-copies-that-spare-the-cluster.md)

## Context

A copy leaves a node when the disk is full, when a filter excludes the node, or when the node is drained. Edgewit moved one such copy at a
time in the whole cluster, and none while any replica anywhere was still being copied. That dates from when a copy took the memory of its
shard and stopped the writes to it. ADR 0468 ended both. A node of 500 shards still left in 500 steps, however many nodes could take them.

OpenSearch moves as many as its limits for each node allow: two that a node takes and two that it sends.

## Decision

- **Copies leave together, within the limits of the nodes.** A node takes at most `node_concurrent_incoming_recoveries` and sends at most
  `node_concurrent_outgoing_recoveries` copies, 2 each by default. The primary of a shard sends its copies. A shard moves one copy at a
  time, and only while its others are in sync.
- **`cluster.routing.allocation.cluster_concurrent_recoveries`** limits the moves of the whole cluster, `-1` for no limit, as in
  OpenSearch. `1` brings the old way back, `0` stops the moves.
- **`indices.replication.max_bytes_per_sec`** is the most that a node sends in a second to replicas that copy its segments. `-1b`, the
  default, lets them share `indices.recovery.max_bytes_per_sec`, as in OpenSearch. Until now nothing held them back.
- **The limits are part of the cluster's state**, because every node computes the same allocation. While a node older than 34.1 is a
  member, one copy moves at a time.

## Consequences

- A cluster of ten nodes empties one by up to 18 copies at once instead of one.
- A disk that gets several copies at once is measured only every 30 seconds. At most two copies are on their way to it, so it can pass its
  low watermark by about two shards.
- Copies that move to even out the nodes are still limited by `cluster_concurrent_rebalance` alone.
- `_cluster/allocation/explain` does not name the deciders `throttling` and `cluster_concurrent_recoveries`.
