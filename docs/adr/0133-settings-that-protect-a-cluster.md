# 0133. Cluster settings that protect a cluster

Status: accepted. Spec §4 (node and cluster APIs), §7 (cluster mode).

## Context

Edgewit accepted, checked and showed seven cluster settings that changed nothing. Four of them are guards an operator
sets and then relies on: `action.destructive_requires_name`, `cluster.blocks.read_only`,
`cluster.blocks.read_only_allow_delete` and `cluster.max_shards_per_node`. A cluster that answers
`"acknowledged": true` to `cluster.blocks.read_only` and then takes a delete is worse than one that refuses the
setting. `cluster.routing.allocation.enable` and `cluster.routing.rebalance.enable` are part of OpenSearch's
instructions for a rolling restart. `indices.recovery.max_bytes_per_sec` limits how fast a shard is copied.

## Decision

- **Six of them work as in OpenSearch 3.10.1. The seventh is refused.**
- **The blocks and names are checked before a request runs**, in one layer (`guards`) in front of the API and behind
  the permission check, on the node the client asked. What a request changes comes from the table that says which
  permission it needs, so the two cannot disagree on what a path means. The error is OpenSearch's
  `cluster_block_exception` (403), naming the indices where OpenSearch names them.
- **Under a block, `PUT /_cluster/settings` passes only when it changes one of the two blocks and nothing else**, as in
  OpenSearch.
- **The node's own jobs follow the blocks.** ISM, rollups, followers' replays and auto-follow wait under either block,
  retention under `read_only`. The audit log and the security API go on: a read-only cluster must still record who tries
  what, and still be able to shut a user out. Snapshot policies go on too, since a snapshot changes no index.
- **The shard limit is checked where the catalog changes**, so creating, opening and restoring an index, a rollover, a
  rollup's target and more replicas all count. It is `cluster.max_shards_per_node` (default `1000`) times the live data
  nodes. A change that adds no shard always passes, also above the limit.
- **Allocation reads the two `enable` settings from the cluster state**, as it does the watermarks. A
  `_cluster/reroute` command ignores them, and a replica takes over from a lost primary whatever they say.
  `_cluster/allocation/explain` lists OpenSearch's `enable` decider.
- **While no replica may be allocated, a replica on a node that left waits for it past
  `index.unassigned.node_left.delayed_timeout`.** No other node could take it, and the node then needs only the writes
  it missed instead of a whole copy.
- **Transient settings are part of the cluster state.** They were kept only by the manager that took them, so a
  transient block would have held on one node, until the next election.
- **All of this reaches the cluster state once every member runs 6.0.** An older member drops fields it does not know,
  and would miss them after its own upgrade.
- **`indices.recovery.max_bytes_per_sec` gets a 400.** A primary's writes wait while the last changes are copied to a
  replica, so a throttle would hold up the writes it is meant to protect. `null` is accepted, and a value kept by an
  older release, or by one of its snapshots, is ignored with a warning in the log. (ADR 0468 changed that: writes go on while
  a shard is copied, and the setting works.)

## Consequences

- This is a major version: requests that passed are refused where one of these settings is set, a node takes at most
  1000 shard copies by default, and `indices.recovery.max_bytes_per_sec` is an error.
- **Documented divergences.** In a cluster, transient settings last until they are removed, also over a restart of all
  nodes. `POST /_aliases` under a block answers without the indices' names. `_delete_by_query` and `_update_by_query`
  are refused at once under a block, also when nothing matches. A job that already runs in the background is not
  stopped by a block. In a cluster, a restore past the shard limit answers `i_o_exception` with the limit's text.
- `index.routing.allocation.enable`, `index.routing.rebalance.enable`, `cluster.max_shards_per_cluster`,
  `cluster.routing.allocation.total_shards_per_node` and `cluster.routing.allocation.allow_rebalance` are still refused
  as unknown. ADR 0141 added the limit of shards per node, and ADR 0308 the two settings of an index.
