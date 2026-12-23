# 0147. Buckets of queries, and which terms get one

Status: accepted. Spec §5 (aggregations). Builds on ADRs 0009, 0035, 0117 and 0145. Replaces what ADRs 0027, 0086, 0093
and 0095 say of `filters`; `top_hits` stays as they have it.

## Context

A dashboard shows the errors beside all requests (`filter`), a shop its whole range beside the hits (`global`), and a data
check the documents without a value (`missing`). Edgewit refused all three. It ran `filters` as one search per bucket, so
a hundred buckets cost a hundred searches, and refused it in a point in time search in a cluster and across clusters.
`terms` had no `include` and `exclude`, and `composite` and `multi_terms` worked at the top only.

## Decision

- **The queries run beside the search's own.** Each query is compiled once for a shard and opened once for a segment. For
  every block of matches the engine moves the query's iterator along and keeps the documents both have. `filters`
  collects the same way, so the documents are read once, whatever the number of buckets.
- **`global` is a second pass** over every document the user may see: a role's filter and an alias's still apply.
- **`include` and `exclude` are checked where a bucket is made**, by the bucket's key. The regular expressions are those
  of `regexp`, and partitions use OpenSearch's hashes, so a value is in the partition OpenSearch puts it in.
- **`min_doc_count: 0` adds the values without a match after the collection.** They come from the field's dictionary,
  as in OpenSearch. When a role or an alias filters the index, they come from the documents the filter shows, so the
  empty buckets name no value of a document the user may not read.
- **`composite` pages wherever it stands**: under `nested`, `reverse_nested` and `filter`, as OpenSearch allows, and
  `multi_terms` under any aggregation. Both still run as chains of one-field levels (ADR 0035).
- **`top_hits` still searches again per bucket**, with the queries of the buckets above it as conditions.
- **Between nodes the states keep their form.** `filters` and `global` come after the other aggregations, so an older
  coordinating node reads the states it knows. A newer one refuses the states of an older node that left some out,
  because the counts would be too low: during a rolling upgrade such a search can answer 500.

## Consequences

- 109 of 124 requests tried on both answer byte for byte as OpenSearch 3.10.1 does, errors included. The rest differ as
  below.
- **Documented divergences:** `terms` may be ordered by `f>_count`, which OpenSearch refuses for a `filter` `f`. A
  `filter` with a value the field cannot hold answers with the `query_shard_exception` of a query. A `filter` on an
  unmapped field has no empty `meta`. Outside `nested`, an aggregation on a field of `nested` objects reads the
  document's values of it, where OpenSearch reads none. With an alias's filter, `min_doc_count: 0` shows only the values
  that filter shows. `doc_count_error_upper_bound` is always 0, as the counts are exact. `top_hits` under `nested` is
  refused with a 400.
