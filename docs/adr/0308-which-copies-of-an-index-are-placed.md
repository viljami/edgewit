# 0308. Which copies of an index are placed and moved

Status: accepted. Spec §7 (cluster mode). Extends ADR 0133 (the same settings of the cluster) and follows ADR 0141 (a limit for one
index).

## Context

`index.routing.allocation.enable` and `index.routing.rebalance.enable` were refused as unknown, so an index definition copied from
OpenSearch with one of them failed. They say for one index what the settings of the cluster say for all.

## Decision

- **The setting of an index comes before the cluster's,** also when it allows more. Without one, the cluster's holds. The values,
  the refusals and the words of `_cluster/allocation/explain` are those of OpenSearch 3.10.1, which names the setting that decided.
- **They hold wherever the cluster's do:** placing a new copy, moving one that may not stay, evening out the nodes, and how long a
  replica waits for a node that left.
- **They are part of the index in the cluster state,** as its limit and its filters are, once every member runs 23.4.0. An older
  member drops fields it does not know.

## Consequences

- An index with `none` that is created in a cluster has no primary and is red until the setting changes, as in OpenSearch.
- **Documented divergence.** A single node outside a cluster places nothing, so there the settings are kept, shown and have no
  effect, like those of the cluster.
