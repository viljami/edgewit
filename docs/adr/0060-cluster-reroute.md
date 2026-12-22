# 0060. Cluster reroute: allocation commands

Status: accepted. Spec §3 (cluster APIs) and §5 (cluster mode). Builds on ADR 0022 (allocation), ADR 0024 (moves)
and ADR 0059 (deciders with reasons). Closes milestone C8 ("filters, awareness, explain, reroute") of the
clustering plan.

## Context

Operators fix allocation by hand with `POST _cluster/reroute`. They move a copy off a node, cancel a stuck
recovery, place a replica, or, as a last resort, force a primary onto a node after its copies are lost. Edgewit
allocated by itself only.

## Decision

- **Commands in the state.** `edgewit-cluster` gains `state::reroute`: the five OpenSearch commands as
  `Reroute` values that name the index and nodes as the request does. `run` applies them in order to a copy of
  the allocation and returns the new allocation and each command's decisions.
  - `move` checks the deciders of ADR 0059 for the target and starts an ADR 0024 move. The new copy is copied
    first, then takes the old one's place, and a moved primary hands over with a new term.
  - `cancel` drops a replica, or the new copy of a move. It cancels a primary only with `allow_primary`; then an
    in-sync replica takes over, and without one the primary stays where it is, since OpenSearch reinitializes it
    from its store.
  - `allocate_replica` places an unassigned replica (missing, or waiting for its node) on a node the deciders
    allow.
  - `allocate_stale_primary` and `allocate_empty_primary` need `accept_data_loss` and a primary whose node is gone.
    The stale command promotes the node's out-of-date replica. The empty command places a new primary on a node
    without a copy. The other copies are dropped and copied again from the new primary.
  Errors and explanations use OpenSearch's messages. Without `explain`, the first refusal fails the request. With
  it, a refused command is reported and skipped.
- **One Raft entry.** The request runs on the elected manager (classified as a metadata request). The manager
  checks the commands against its state, then commits `Command::Reroute`, which every node applies with the same
  `run`, skipping a command the state no longer allows. Allocation runs after, as after every command.
- **Version gate.** Older nodes cannot read `Command::Reroute`, so commands are refused until every member runs
  3.21.0 or later. An empty request still answers.
- **Outside a cluster**, the node checks the commands against the state ADR 0059 builds for it, and changes
  nothing.
- The answer is `acknowledged` and the `_cluster/state` parts `metric` selects: by default all but `metadata`, as
  OpenSearch. The security action is `cluster:admin/reroute`.

## Consequences

- A copy can be moved to a chosen node, and the replicas of a dead zone can be forced elsewhere.
- The count balancer may later move a copy back, as OpenSearch's balancer may, unless
  `cluster.routing.rebalance.enable` forbids it (ADR 0133).
- **Divergences:**
  - Nodes print as `{name}{id}{address}`.
  - `retry_failed` does nothing, because Edgewit does not count failed allocations.
  - The `state` shown after `dry_run` is the current one.
  - `allocate_empty_primary` refuses a node that holds a copy, so that its data is not silently reused, and
    `allocate_stale_primary` refuses a node without one.
