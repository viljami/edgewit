# 0357. The best objects of a bucket, and of a sample

Status: accepted. Spec §5 (aggregations). Amends ADR 0017, ADR 0217 and ADR 0277.

## Context

`top_hits` runs as one search per bucket: the buckets above it are written as a query for their documents (ADR 0017). Two places had
no such query, so it was a 400 there: under `nested` and `reverse_nested`, where a bucket holds objects and not documents, and in a
`sampler` or `diversified_sampler`, whose documents only the shard knows, while it searches.

## Decision

- **A bucket has two queries**, one for its documents and one for its objects (`aggs/top_hits/scope.rs`). `nested` turns the
  conditions so far into those of the documents around it, `reverse_nested` turns them back.
- **The hits are inner hits.** The search is for the documents, with a `nested` query for the objects and its `inner_hits`, in the
  order of the best object of each. `aggs/top_hits/objects.rs` puts the objects of these documents in one order.
- **It reads on until no better object can be hidden.** A document shows its place by its best object, so the first `from` + `size`
  documents have the answer. With several sort keys that may not hold, and more documents are read, up to 10,000.
- **A sample is listed.** Beside what else is in the bucket, the engine runs a `terms` on `_index` with one on `_id` inside
  (`picked.rs`). Nodes send each other these as any other buckets, and the search for the hits asks for the ids.
- **In a cluster**, the node that is asked writes the same queries as JSON and sends them out (`cluster/deferred/objects.rs`).

## Checked

51 aggregations, asked of OpenSearch and Edgewit by the compat tests, of one node in the core's tests, and of a cluster through a
node that holds no shards.

## Consequences

- Divergences: `size: 0` shows no hits where OpenSearch answers with a 400, and hits sorted by a
  field may have their score, as a sort key or with `track_scores`, where OpenSearch fails. `explain` shows how the document came by its score, and `_doc` as a sort key counts documents, not objects.
  Hits do not name their `matched_queries`.
- `top_hits` stays refused under `variable_width_histogram`. Samplers, `significant_terms` and `significant_text` stay refused under
  `nested` (they work since [ADR 0508](0508-samples-of-objects.md)).
- Each bucket costs a search, as before. A sample of many documents costs a list of their ids.
