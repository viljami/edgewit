# 0157. Ingest pipelines run before a document is routed

Status: accepted. Spec §5 (Ingest pipelines). Builds on ADR 0022 and ADR 0042, and lifts their limit for clusters.

## Context

An ingest pipeline may change a document's `_index`, `_id` and `_routing`, which together choose its shard. In a cluster
Edgewit first sent a write to the node with the shard and ran the pipelines there, so a pipeline that moved a document was
refused with a 400 and a `_routing` that it set was ignored. `date_index_name`, which exists to move documents, worked on a
single node only. OpenSearch runs the pipelines on an ingest node first and routes what they leave.

## Decision

- **The node that the client asks runs the pipelines**, for `_doc`, `_create` and `_bulk`, before it looks up the shard and
  before it creates a missing index: only the index where the document ends up is created. Every node has every pipeline, so
  no write travels to a special node first.
- **The node with the shard runs none.** The write is marked with the transport header `x-edgewit-ingested`. The node that a
  client asks removes the header from the client's request, so no client can skip a final pipeline.
- **`_reindex` runs them on each node that reads**, and marks the `_bulk` it writes through. Its request always carries the
  user to the other nodes, because a pipeline may move a document only where the user may write.
- **An operation that a pipeline breaks fails alone.** An id over 512 bytes or a bad index name becomes the error of its
  item, since as a line of a node's `_bulk` it would refuse the whole request.
- **Rolling upgrades.** While a node older than 7.13 is in the cluster, the node with the shard runs the pipelines and
  refuses to move a document, as before.

## Consequences

- `date_index_name`, and pipelines that set `_index`, `_id` or `_routing`, do in a cluster what they do on one node. The 17
  comparison tests for ingest give OpenSearch's answers from a cluster of four nodes too.
- The work of pipelines falls on the nodes that clients write to. Clients that spread their writes spread it.
- Writes that Edgewit's own jobs make, such as rollups, have no user. Their pipelines run at the shard and may not move a
  document.
- `_update` runs no pipeline, on one node or in a cluster.
