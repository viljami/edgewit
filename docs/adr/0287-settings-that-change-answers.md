# 0287. Index settings that say how an index is asked

Status: accepted. Spec §4 (index settings).

## Context

After ADR 0285, the index settings that Edgewit still refused as unknown are those that change answers. Storing them without effect would be a lie, so each has to work.

## Decision

- **`index.query.parse.allow_unmapped_fields: false`** refuses a search that names a field the index lacks, in queries, sorts, `collapse`, `fields` and aggregations: a typo is a 400 instead of no hits. One module knows which fields a query names; the `percolator` field, whose queries always obeyed this rule, uses it too. Patterns, and `exists` on an object, name nothing in particular and pass.
- **`index.query_string.lenient: true`** is the `lenient` of a `query_string` that does not give one. `simple_query_string` and `match` do not read it, as in OpenSearch.
- **`index.query.max_nested_depth`** (20) counts `nested` queries in each other, and the `nested` aggregations around them. It is checked before anything is read. Edgewit has always refused a `nested` query on a path that is not deeper than the one around it, so the default refuses nothing that worked, except where `index.mapping.depth.limit` was raised above 20 and all of it is used.
- **`index.analyze.max_token_count`** (10,000) was a constant. With `explain`, every step of the analysis counts, also one whose tokens a later filter removes.
- **`index.write.wait_for_active_shards`** is what a write waits for when it does not say it (ADR 0024). More copies than the index has are refused when it is set.
- **`index.mapper.dynamic`** is kept and shown, and ignored: OpenSearch does the same.
- **The filters of `filter`, `filters` and `adjacency_matrix`** give the cause of an error alone, without `failed to create query:`, as OpenSearch does. The comparison of the depth error showed it.

## Consequences

- The first two change only while the index is closed, the others at any time.
- **Documented divergences.** `shards_acknowledged` of a new index is `true` without waiting for the copies of `index.write.wait_for_active_shards`; OpenSearch waits up to 30 seconds and then answers `false`. A `nested` aggregation at the depth limit works, where OpenSearch 3.10.1 answers a 500 `no_such_element_exception`.
- `index.routing.allocation.enable` is still refused as unknown. So was `index.percolator.map_unmapped_fields_as_text`, until ADR 0291.
