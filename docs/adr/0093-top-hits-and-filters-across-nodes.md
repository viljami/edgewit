# 0093. `top_hits` and `filters` across nodes

Status: accepted. Spec §5 (aggregations). Milestone C14 of the clustering plan ("reads without refusals"), part 2b.
Lifts the cluster refusal of `top_hits` and the `filters` aggregation (ADR 0022) for shards on more than one node.
`filters` runs in the aggregation engine since ADR 0149, on every node.

## Context

A single node never runs `top_hits` or `filters` in its aggregation engine: once the buckets are known it runs each
as a search of the bucket's documents (ADR 0017), the request's query limited to the bucket by its key. Those
searches built parsed queries that cannot cross the transport, so in a cluster a search with either aggregation
needed every searched shard on the coordinating node and was otherwise refused with 400. OpenSearch runs `top_hits`
on each shard and merges the shards' hits, and `filters` as an ordinary bucket aggregation.

## Decision

- **The shards leave them out, as one node's aggregation engine does.** Every shard aggregates the request's other
  aggregations and the coordinating node reduces them as before.
- **The coordinating node runs them as searches over the cluster.** It walks the reduced buckets, and for each
  `top_hits` and each `filters` bucket it searches the cluster with the request's query, filtered by the keys of the
  buckets above it: a `term` for a `terms` bucket, a `range` for a histogram, date histogram or range bucket. The
  bucket's query is query DSL, so these are ordinary `_search` requests that every node already answers; one function
  of the core gives the key's query to both a single node and a cluster.
- **A `top_hits` keeps its options:** `from`, `size` (3 by default), `sort`, `_source` and the other search keys it
  takes, with every hit counted. A `filters` bucket is a search of size 0 with the bucket's sub-aggregations, so a
  `top_hits` or `filters` inside it runs the same way, one level down.

## Consequences

- Searches with `top_hits` and `filters` aggregations answer from any node of a cluster, with the buckets a single
  node gives.
- They cost one search over the cluster per `top_hits` per bucket and per `filters` bucket, as they cost one search
  of the node's shards on a single node.
- Rollup indices still need every searched shard on one node, and cross-cluster search still refuses these
  aggregations.
