# 0405: Nodes drained for a deployment

- Date: 2026-12-27
- Builds on: ADR 0055 (copies move off a node), ADR 0212 (zones out of service)

## Context

A new version goes out as new nodes beside the old ones, or a group of nodes is restarted at once. Whoever stops a node with primaries
on it makes the cluster promote replicas, and shards without one are gone until the node is back.

OpenSearch 3.10 has `POST /_cluster/deployment/{deployment_id}/drain` for it: the primaries leave the nodes with the given attributes before
anybody stops them, and `finish` ends it.

## Decision

- **A drained node keeps no primary and gets none.** Allocation has one more rule, next to disks, filters and awareness, and moves the
  primaries the way it empties a full disk: one shard at a time, copied while it is written to, and handed over once the copy is
  complete. Replicas stay, and new ones may still come.
- **A primary that has nowhere to go stays.** It needs a node that holds no copy of its shard and is not drained. A new index whose
  primaries fit on no node waits, as in OpenSearch.
- **`_cluster/allocation/explain` names the decider** `deployment`, with OpenSearch's reason, only where it says no.
- **Deployments are metadata.** They are in `deployments.json` on every node, survive a restart of all of them, and are shown under
  `metadata.deployment` of `_cluster/state`.
- **Every node has to know them.** While a node of an older version is a member, a drain is refused with a 400. All nodes
  place shards by the same rules, so none may lack one.

## Differences that stay

- An attribute that is `null` is a 400 with a reason. OpenSearch answers with a 500. A list or an object is a 400 too. OpenSearch makes a text of it
  that no node has, and the drain does nothing.
- A node outside a cluster keeps its primaries and gives new indices theirs. OpenSearch's single node leaves new indices red.

## Consequences

- With two data nodes and a replica of each shard, nothing can move: each node has a copy already. The guide says so.
- The setting touches how `edgewit-cluster` places shards. The new field is optional, so older data is read as it is.
