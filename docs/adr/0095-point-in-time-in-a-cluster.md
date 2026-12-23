# 0095. Point in time in a cluster

Status: accepted. Spec §5 (point in time). Milestone C14 of the clustering plan ("reads without refusals"), part 3b.
Lifts the cluster refusal of point in time (ADR 0034), on the parts ADR 0094 built for scroll.
`filters` runs in the aggregation engine since ADR 0147, on every node.

## Context

A point in time pins the searchers of an index's shards on one node, and a `/_search` with `pit` reads them (ADR
0034). In a cluster the shards are on several nodes, so it was refused with 400. Scroll in a cluster (ADR 0094)
already opens a part of a context on each node holding a searched shard, pages every part and reduces the partials.
OpenSearch's point in time id names a reader context on each shard's node in the same way.

## Decision

- **Creating a point in time opens a part on each node** holding a searched shard, pinned as it is now, without a
  first page. The coordinating node keeps a context naming the parts; `_shards` counts the shards opened.
- **A search with `pit` runs on every part** with the request as sent (its `from`, `size`, sort and `search_after`),
  and the coordinating node reduces the partials as it reduces any search, renewing every part's keep-alive when
  `pit.keep_alive` is given. Every shard keeps its place among all the point in time's shards, so `_shard_doc` and
  `search_after` page over all nodes.
- **Any node can use or free a point in time:** its id names the node that opened it, a `/_search` with `pit` runs
  there, and freeing it frees every part. Listing or freeing `_all` runs on every node; each lists only the points in
  time it opened, never the parts it holds for another node.
- **Not yet in a point in time search in a cluster:** `top_hits` and `filters` aggregations and `collapse` with
  `inner_hits`, which search again once the first results are known (ADR 0092, ADR 0093): they are refused with 400
  rather than searched outside the point in time.

## Consequences

- Point in time works from any node of a cluster, with the hits a single node gives.
- A point in time in a cluster costs one context per node holding a searched shard, counted against that node's
  limit.
- `slice` is not there yet (part 3c).
