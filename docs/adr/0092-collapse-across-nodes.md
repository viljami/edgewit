# 0092. `collapse` across nodes

Status: accepted. Spec §5 (field collapsing). Milestone C14 of the clustering plan ("reads without refusals"), part
2a. Lifts the cluster refusal of `collapse` (ADR 0022) for shards on more than one node. How a shard finds the best document of
each value: [ADR 0242](0242-collapse-in-one-pass.md).

## Context

A single node collapses with a `terms` aggregation of the values, a search of size one per value for its best
document, and the request over those documents (ADR 0017). In a cluster this needed every searched shard on the
coordinating node, so a collapsed search of an index spread over nodes was refused with 400. OpenSearch collapses on
each shard and keeps, on the coordinating node, the best hit of each value; `inner_hits` are a later "expand" phase,
one search per group.

## Decision

- **Each shard collapses its own documents.** In the query phase a shard finds the best document of each of its
  values exactly as a single node does over its shards, and returns those documents as partial hits, sorted by the
  request's sort, with the value in `fields`, and its total of uncollapsed matches.
- **The coordinating node keeps the best hit of each value.** It orders every shard's hits by the request's sort,
  keeps the first hit of each value and then applies `from` and `size`. A group that is in the global top `from +
  size` is in its best shard's top `from + size`, so each shard returning its own top window is enough. The total is
  the sum of the shards' totals, as without `collapse`.
- **`inner_hits` are searches of each group over the cluster.** For each kept hit and each `inner_hits`, the
  coordinating node searches the request's query filtered with a `term` on the value, with the `inner_hits`' `from`,
  `size` (3 by default), `sort` and `_source`.

## Consequences

- Collapsed searches answer from any node of a cluster, with the hits a single node gives.
- A shard does one search per value, as a single node does; `inner_hits` cost one search per group shown.
- `top_hits` and `filters` aggregations still needed every searched shard on one node; ADR 0093 lifts that.
