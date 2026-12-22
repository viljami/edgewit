# 0091. `_validate/query` and `_explain` in a cluster

Status: accepted. Spec §5 (`_validate/query`, `_explain`). Milestone C14 of the clustering plan ("reads without
refusals"), part 1. Lifts the cluster refusal of ADR 0045.

## Context

Both APIs were refused in a cluster (ADR 0045): they compile the query against a shard, and the coordinating node
may hold no copy of the index. OpenSearch sends `_validate/query` to one shard of each index (every shard with
`all_shards`) and `_explain` to the shard of the document.

## Decision

- **`_explain` goes to the document's shard.** The coordinating node routes `/{index}/_explain/{id}` like a document
  `GET`: to the node holding the started primary of the shard the id hashes to, which answers from its copy.
- **`_validate/query` goes to the shards' nodes.** The coordinating node picks a started copy of shard 0 of each index
  (with `all_shards`, of every shard), sends each node the body (with the `q` parameters applied) and its shards over
  the transport (`/_cluster_internal/validate`), and joins the results in index and shard order. Each node compiles
  the query against its copy and answers the explanation or the error as text, so the answer is the single node's.
  A shard without a started copy is a 503.
- **A user whose roles restrict documents or fields** is still refused `_validate/query` in a cluster, as searches
  are, until document- and field-level security work in a cluster (milestone C15).

## Consequences

- Dashboards' query checks and `_explain` work against any node of a cluster.
- The explanation of a non-`all_shards` validation is shard 0's, where OpenSearch picks a random shard; the query's
  validity is the same on every shard.
