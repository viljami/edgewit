# 0141. Weighing each index, and limits per node

Status: accepted. Spec §5 (cluster mode). Extends ADR 0024 (shard balance), ADR 0057 (allocation filters) and ADR 0133
(the settings that protect a cluster).

## Context

Edgewit evened out how many copies each node holds, whatever index they belong to. All shards of the index that takes
today's writes could then be on one node, for example on one that just joined and is still nearly empty.

OpenSearch's balanced allocator weighs a node by its copies in all (`cluster.routing.allocation.balance.shard`, 0.45)
and by its copies of the same index (`balance.index`, 0.55), and moves a copy when two nodes differ by more than
`balance.threshold` (1.0). It does not weigh shard sizes; only the disk watermarks look at bytes. The roadmap named
"balancing by shard size" as a gap, which it is not.

`cluster.routing.allocation.total_shards_per_node` and `index.routing.allocation.total_shards_per_node` limit how many
copies one node holds.

## Decision

- **A copy goes to the lightest node, by OpenSearch's default weights.** This covers new copies, copies that leave a
  node they may not stay on, and moves that even the nodes out. The weights are whole numbers (twentieths), so every
  node computes the same.
- **The move that gains the most goes first**, one at a time as before (ADR 0024). Every move makes the sum of the
  squared counts smaller, so moving ends.
- **Both `total_shards_per_node` settings work as OpenSearch's `shards_limit` decider.** `-1` (the default) and `0` are
  no limit. A copy no node may take stays unassigned. A node past a lowered limit has copies moved off.
  `_cluster/allocation/explain` lists the decider, and a `_cluster/reroute` command obeys it.
- **All of this applies once every member runs the release that has it.** Until then every node evens out totals alone,
  because all must allocate alike, and the limits are not published.

## Consequences

- After the last node of a rolling upgrade, some shards may move, one at a time.
- **Documented divergences.** The weights and the threshold cannot be set. The limits on primaries alone
  (`total_primary_shards_per_node`) are refused as unknown, as before. A single node outside a cluster holds every shard,
  whatever the limits.
