# 0094. Scroll in a cluster

Status: accepted. Spec §5 (scroll). Milestone C14 of the clustering plan ("reads without refusals"), part 3a. Lifts
the cluster refusal of scroll (ADR 0034).

## Context

A single node opens a scroll as a context over its shards, each with the searcher it had when the scroll opened, and
answers each page with a `search_after` from the last hit sent, on the client's sort with `_shard_doc` as the
tie-breaker (ADR 0034). The context lives in the node's memory, so in a cluster a scroll was refused with 400.
OpenSearch keeps a reader context on each shard's node and names them all in the scroll id, so any node can continue
the scroll.

## Decision

- **Each node holds a context over its own shards.** The coordinating node plans the search as any search (one copy
  of each shard) and asks each node, over the transport, to open a context over its shards, pinned as they are now,
  and to answer the first page as partials. The coordinating node reduces the partials as it reduces any search, and
  keeps a context of its own that names the nodes' contexts.
- **`_shard_doc` numbers the shards over the whole scroll.** Every shard gets its place among all the scroll's
  shards, ordered by index name and shard number as the reduce orders them, so the tie-breaker orders the hits of
  every node and each node continues after the same last hit.
- **Each page asks every node for its next hits after the last hit sent,** with the keep-alive renewed on every node,
  and reduces them. A node's context that expired, or a node that left, ends the scroll with OpenSearch's
  `search_context_missing_exception`.
- **The scroll id names the coordinating node.** Any node sends a request on a scroll to the node that opened it, so a
  client behind a load balancer can continue or free it anywhere. Freeing a scroll frees every node's context and
  counts their shards in `num_freed`; freeing `_all` runs on every node.
- **A restricted user's scroll** sends the user's identity with each node's open, as a search does (ADR 0040), and the
  node applies the user's document- and field-level security to its context.

## Consequences

- Scroll works from any node of a cluster, with the pages a single node gives.
- A scroll in a cluster costs one context per node holding a searched shard, counted against that node's limit of
  open scrolls.
- Point in time builds on the same parts (ADR 0095); `slice` is not there yet (part 3c).
