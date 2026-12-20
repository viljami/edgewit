# 0063. Cluster state at scale

Status: accepted. Spec §5 (cluster mode). Builds on ADR 0022 (Raft cluster state), ADR 0061 (task queue) and
ADR 0062 (metadata diffs). Closes milestone C9 ("cluster state at scale") of the clustering plan.

## Context

C9 asks that a cluster of 100 nodes and 10,000 shards stays responsive, proven by a test. Its parts were: a
real task queue with batching (ADR 0061), metadata diffs (ADR 0062), a compact Raft log, and dedicated
cluster-manager nodes. The last two already hold:

- The Raft log is compacted: the state machine takes a snapshot every 200 entries and the log keeps 50 entries
  behind it (`snapshot_policy` and `max_in_snapshot_log_to_keep`, ADR 0022), so the log on disk stays small
  however long the cluster runs. A node that falls behind receives the snapshot.
- A node with `node.roles: [cluster_manager]` votes and may be elected but holds no shard, since allocation
  places copies only on `data` nodes. That is OpenSearch's dedicated cluster-manager node.

## Decision

- **A scale test.** `crates/edgewit-cluster/tests/scale.rs` builds the state of 100 data nodes and 2,000 indices
  of five shards (10,000 shards) through the same commands the cluster applies, and checks that:
  - the shards spread evenly, 100 on each node;
  - each command (a join, a node leaving, the clock, a metadata diff) applies within a budget that is an order
    of magnitude above its cost in a debug build, so only a change in complexity fails it;
  - one new index publishes a diff under 1 KiB, more than a hundred times smaller than the whole metadata.
- Every node applies each command and reallocates in full, which costs milliseconds at this size, so no
  incremental allocation is needed yet.

## Consequences

- A change that makes applying a command grow faster than the cluster, or that publishes whole metadata again,
  fails a test.
- The state machine still writes the whole state to `state.json` after each batch; at 10,000 shards that is
  about 400 KB. Batching (ADR 0061) keeps it to one write per batch.
