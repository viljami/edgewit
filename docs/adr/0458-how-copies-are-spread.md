# 0458: How copies are spread over the nodes

- Date: 2026-12-29
- Changes: [ADR 0024](0024-shard-balance-and-replica-reads.md), [ADR 0141](0141-weighing-each-index.md), [ADR 0051](0051-delayed-allocation.md)

## Context

A cluster evened out its nodes with OpenSearch's default weights and one move at a time, and nothing about that could be set. Primaries did not count apart:
after a node restarts, its replicas come back but its primaries do not, so one node ends up with most of the primaries and most of the indexing work.
Two nodes on one machine could hold both copies of a shard.

## Decision

- **Twelve settings of OpenSearch's balanced allocator and its deciders apply,** `cluster.routing.allocation.*`: `balance.shard`, `balance.index`, `balance.threshold`,
  `balance.prefer_primary`, `rebalance.primary.enable`, `rebalance.primary.buffer`, `primary_constraint.threshold`, `allow_rebalance`, `cluster_concurrent_rebalance`,
  `shard_movement_strategy`, `move.primary_first` and `same_shard.host`. Values, defaults and refusals are OpenSearch's.
- **Two copies move at a time,** OpenSearch's default of `cluster_concurrent_rebalance`, where one did.
- **A new copy prefers a node below its share of the index.** OpenSearch adds a million to the weight of a node that holds as many copies of the index as its part of them all.
  Without that, a new index went whole to a node that had just joined.
- **Weights are whole numbers,** millionths of the settings. Every node allocates by itself from the same state, and sums of floating point numbers may differ with
  the order they are added in.
- **Primaries are spread by moves of primaries alone.** With `prefer_primary` or `rebalance.primary.enable` OpenSearch adds the million to a node with its share of primaries, which also moves
  replicas away from it. Here a primary moves when a node has at least two more than another, and replicas keep following the weights. Each such
  move makes the sum of the squared counts smaller, so moving ends.
- **`awareness.balance` refuses an index whose copies are no multiple of the zones,** with OpenSearch's `validation_exception`, at creation, in templates and in changes of
  `number_of_replicas`. Indices that start with a dot are exempt.
- **`unassigned.node_left.delayed_timeout` is the cluster's default** for the index setting of ADR 0051.
- **The settings apply once every member runs this version.** Until then the nodes allocate as before, because all must do it alike.
- `_cluster/allocation/explain` tells which decider keeps copies from moving: `cluster_rebalance`, or `concurrent_rebalance` with `throttled`.

## Left out

- The limits of recoveries (`node_concurrent_recoveries`, `node_initial_primaries_recoveries` and the others). `indices.recovery.max_bytes_per_sec` is refused for the same reason
  (ADR 0133): Edgewit does not queue recoveries. (ADR 0468 added them.)
- `total_primary_shards_per_node`, which OpenSearch allows only with remote storage.
- `load_awareness.*`, `disk.include_relocations`, `disk.reroute_interval`, the timeouts and priorities of the allocator, and the settings of warm nodes.

## Consequences

- Copies that may no longer stay on their node still leave it one at a time.
- With one replica on two nodes no primary can move: the other node has the replica. `_cluster/reroute` cannot change that either.
- With `no_preference` a replica leaves first, since it interrupts no writes. OpenSearch takes the copies node by node.
