# 0055. Copies move off a disk past the high watermark

Status: accepted. Spec §5 (cluster mode). Builds on ADR 0024 (moves) and ADR 0054 (disk watermarks). Part 2 of
milestone C7 ("disk-aware allocation") of the clustering plan.

## Context

With ADR 0054 a node past the high watermark gets no new copy, but keeps every copy it holds; as they grow it heads
for a full disk. OpenSearch's disk threshold decider says such a shard can no longer remain, and the balancer moves
it to a node with room.

## Decision

- **Allocation starts a move off a node past the high watermark** before any move that only evens out counts. It
  moves a replica the node holds before a primary, to the live data node with the fewest copies that is below the
  low watermark and holds no copy of that shard (the lowest id among equals). It uses ADR 0024's move: the new copy
  is copied like a replica and takes the old one's place once in sync; a moved primary hands over with a new term.
- **One move at a time,** and only while no copy is moving or being copied, so a full node is emptied step by step
  and the cluster never copies more than one shard for it at once. Unlike count balancing, a replica that waits
  unassigned (for example because every other node is past the low watermark) does not hold the move back.
- **Moves stop by themselves:** once the manager measures the node below the high watermark again (ADR 0054), or
  when no node below the low watermark can take the copy.
- **Version gate.** A node of 3.15 would not start these moves and would apply the same command differently, so
  allocation moves copies off full disks only once every member runs 3.16.0 or later.

## Consequences

- A node whose disk fills past the high watermark sheds copies until it is below it again, without an operator.
- **Divergences:** OpenSearch may run several such moves at once (`cluster.routing.allocation.cluster_concurrent_
  rebalance`, `node_concurrent_recoveries`); Edgewit runs one. It does not pick the copy by size, so it may move more
  copies than OpenSearch would to free the same space. The flood stage still blocks nothing (part 3).
