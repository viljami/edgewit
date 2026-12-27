# 0301. The `index_filter` of `_field_caps`

Status: accepted. Spec §4 (Grafana). Amends ADR 0027, which refused it.

## Context

A dashboard over daily indices asks which fields it can offer, and with `index_filter` only for those of the days it shows.
OpenSearch rewrites the query on each shard and leaves out the index when what remains finds nothing. It does not run the query:
an index stays whenever the mapping and the dates cannot rule it out.

## Decision

- **The same rules, read from the mapping.** An index is left out for `term`, `terms`, `prefix`, `wildcard`, `fuzzy`, `exists` or
  `range` on a field it does not have, for a `_index` or a `constant_keyword` with another value, for `ids` and `terms` without
  values, and for a `bool`, `constant_score`, `boosting`, `function_score` or `script_score` that such a query decides. Any other
  query keeps it, also one that matches no document.
- **Dates are asked for, by up to two searches.** A `range` on an indexed `date` or `date_nanos` can match unless every date lies before
  it or every date after it. Edgewit has no list of the smallest and largest date per shard; it searches the index for one document
  on each side, and stops at the first. Those are ordinary searches: they run over the nodes of a cluster and with the user's rights,
  so an answer tells nothing about documents that the user may not see.
- **A date that is none leaves the index out,** as in OpenSearch, which drops the shard's error.
- **`_count` and `_explain` give a query's error as OpenSearch does,** which reads all three bodies with the same code: under a
  `parsing_exception` "Failed to parse" with its place. Until now they gave the cause alone.

## Checked

120 queries on an index with documents and one without, each asked of OpenSearch 3.10.1 and Edgewit by the compat tests and read by
Edgewit's own.

## Consequences

- Nothing changes on disk or between nodes.
- **Documented divergences:** in an index with several shards, a range that falls between the dates of one shard and those of
  another keeps the index; OpenSearch looks at each shard alone. A `terms` query with values from a document is read with those
  values, where OpenSearch keeps every index.
