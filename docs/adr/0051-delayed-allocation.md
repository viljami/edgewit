# 0051. Delayed allocation: replicas wait for a node that left

Status: accepted. Spec §5 (cluster mode), §4 (index settings). Builds on ADR 0023 and ADR 0024. Part 1 of milestone C6
("survive a reboot") of the clustering plan toward OpenSearch's level.

## Context

When a data node dropped out, Edgewit dropped its replicas at once and copied them whole to the other nodes; when the
node came back seconds later it was copied to again. On an edge cluster a reboot, a power blip or a short network
cut is the common case, so every one cost two full copies of the node's shards over the network and SD card wear.
OpenSearch waits instead: `index.unassigned.node_left.delayed_timeout` (default `1m`) keeps a replica allocated to
the node that left, unassigned and counted in `delayed_unassigned_shards`, and only gives it to another node once
the timeout passes.
<https://docs.opensearch.org/3.10/api-reference/index-apis/update-settings/>

## Decision

- **The setting.** `index.unassigned.node_left.delayed_timeout` is accepted on create and on `PUT /{index}/_settings`
  as an OpenSearch time value, one minute by default; `GET /{index}/_settings` shows it when set. A value without a
  unit (other than `0`) or below zero is OpenSearch's `illegal_argument_exception`.
- **Time in the cluster state.** Allocation runs when a Raft entry is applied and must give the same result on every
  node, so it cannot read a clock. The manager now proposes `LiveAt { live, at }` in place of `Live`, with its clock
  in milliseconds since the Unix epoch; the state records when each member that drops out left (`left`) and keeps the
  largest clock seen (`clock`). While a replica waits, the manager proposes `Tick(now)` once the earliest wait has
  run out (`ClusterState::next_expiry`), so allocation sees the time pass.
- **What waits.** A replica on a member that is not live stays allocated to it while the member left less than the
  index's timeout ago. It is never in sync while away, so it cannot take over, is not written to, and is not copied
  to. A primary whose node leaves hands over to an in-sync replica as before (the term grows), and its old node keeps
  a waiting replica. When the node returns in time, its copy is caught up from the primary; once the time is up, or
  when the member is removed, the copy is dropped and allocated to another node as before.
- **Reporting.** A waiting replica is `UNASSIGNED` in `_cat/shards`, counted in `unassigned_shards` and
  `delayed_unassigned_shards` (so the cluster is yellow), and shown in `_cluster/state` with `unassigned_info`
  `{"reason": "NODE_LEFT", "delayed": true}`.
- **Rolling upgrades.** A node older than 3.12.0 cannot read `LiveAt` or `Tick`, so the manager proposes `Live` until
  every member runs 3.12.0 or later. `Live` applies as `LiveAt` at the state's last clock.

## Consequences

- A node that is back within a minute costs one catch-up copy of its replicas instead of two full copies, and no
  other node takes on its shards meanwhile. Writes do not wait for an away replica.
- The catch-up is still a whole copy of each shard (ADR 0023). Sending only the operations the copy missed is the
  next part of C6.
- **Divergences:** a primary's old node always keeps a waiting replica, while OpenSearch decides that per allocation
  attempt; the manager's clock moves the waits, so a new manager with a clock far off the old one ends or extends
  them early or late (the state's clock never goes back). The cluster-wide default
  (`cluster.routing.allocation.node_left.delayed_timeout` is not an OpenSearch setting) stays per index only.
