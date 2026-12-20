# 0059. Allocation explain: why a copy is where it is

Status: accepted. Spec §3 (cluster APIs) and §5 (cluster mode). Builds on ADR 0022 (allocation), ADR 0054 to
ADR 0058 (disk, filters, awareness). Part 3 of milestone C8 ("filters, awareness, explain, reroute") of the
clustering plan; `_cluster/reroute` follows separately.

## Context

When a cluster turns yellow or red, operators and tools ask `GET _cluster/allocation/explain` which node refuses
a copy and why. Edgewit's allocation had grown four reasons to refuse a node (a copy already there, filters, disk
watermarks, awareness), but nothing could tell an operator which one applied.

## Decision

- **Deciders with reasons.** `edgewit-cluster` gains `state::explain::Deciders`. For a copy and a node it answers
  each decider allocation applies, under OpenSearch's names and with OpenSearch's reasons:
  - `replica_after_primary_active`: a replica waits for an active primary.
  - `same_shard`: one copy per node.
  - `filter`: the cluster's filters, then the index's, naming the setting and filters that refuse, as OpenSearch
    prints them.
  - `disk_threshold`: the low watermark for a replica or a move, the high one for a new primary or for staying.
  - `awareness`: a missing attribute, or a value over its share.
  The filter and awareness checks reuse the code allocation runs (`Filters::refusal`, `Spread::refusal`), so
  explain and allocation cannot disagree. Awareness now counts copies as OpenSearch's decider does: a copy already
  on the node counts when it stays, and a new copy adds one.
- **The endpoint.** `GET|POST /_cluster/allocation/explain` reads the replicated state on whichever node it reaches.
  No transport call is needed, and the manager is not involved. The copy is picked as OpenSearch's
  `findShardToExplain` picks it, with the same errors. The answer follows `ClusterAllocationExplanation`:
  - for an unassigned copy, the allocate decision;
  - for a started copy, the remain decision, then the move decision when it may not stay, or the rebalance
    decision when it may;
  - for a copy being copied or moved, an explanation.
  Every live data node is listed with its weight ranking, by copies held. A node may take a moved copy only when it
  holds at least two fewer copies, as the count balancer moves (`worse_balance` otherwise).
- **Outside a cluster** the node builds the state it would have alone: it holds every primary, and replicas are
  unassigned (`same_shard`), as a single OpenSearch node explains them.
- Read only: no state change, no version gate. The security action is `cluster:monitor/allocation/explain`.

## Consequences

- `GET _cluster/allocation/explain` on a yellow cluster names the deciders that keep each node from taking the
  replica. The cluster awareness test checks this for a forced zone.
- **Divergences:**
  - Edgewit keeps no allocation ids or store information, so there is no `store`, no `allocation_id`, and no
    `a[id=…]` in shard descriptions.
  - Shard sizes are unknown, so they count as 0. Free space is shown in bytes, and `include_disk_info` adds nothing.
  - `unassigned_info.reason` is `NODE_LEFT` (at the time the node left) or `INDEX_CREATED` (at the index's creation
    date), since Edgewit does not record why a copy was unassigned.
  - An unknown shard number is a 400 `illegal_argument_exception` (`no such shard`), not a 404.
