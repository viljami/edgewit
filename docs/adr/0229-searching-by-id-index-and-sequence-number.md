# 0229. Searching by `_id`, `_index` and `_seq_no`

Status: accepted. Spec §4 (search).

## Context

`_id`, `_index` and `_seq_no` are fields to OpenSearch: a query names them, a sort orders by them, an aggregation counts
their values. Edgewit read them as fields that no mapping has. A `term` on `_id` found nothing, so a `must_not` around it
excluded nothing: `_delete_by_query` with "all but this `_id`" deleted that document too. Only the `ids` query worked.

## Decision

- **A query on one of them becomes another query before it is compiled,** in one place (`search/metadata.rs`), for each index:
  - `_id`: an `ids` query.
  - `_index`: every document of the index or none, by its name, its aliases and its data stream, with `*` patterns, date math and
    `_all`.
  - `_seq_no`: a `range` of whole numbers.
- **What a field can't be asked is an error,** OpenSearch's own: `range` on `_id`, `regexp` on `_index`, any query on `_version` or
  `_source`.
- **Sorts and aggregations read columns.** `_seq_no` has one on disk (ADR 0171). `_id` gets one in memory from the index's terms,
  as OpenSearch loads its fielddata. `_index` has none: every document is missing it, and `missing` is the index's name.
- **`docvalue_fields`** shows the three from the hit itself.
- **SQL** may select `_id` and `_index`.

No format on disk or between nodes changes.

## Checked

Seven compat tests on OpenSearch 3.10.1 and on Edgewit, a cluster of three nodes, and 1,296 requests sent to both servers:
every kind of query, sort and aggregation on ten metadata fields.

## Consequences

- A role's document filter may name `_id` and `_index`.
- **Documented divergences:**
  - An index made before 9.0.0 has no column of `_seq_no`: a query, sort or aggregation on it finds no values there.
    `_reindex` gives the column.
  - An empty `_index` in a query is a 400; OpenSearch answers 503.
  - `term` on `_routing` scores 1.0; OpenSearch weighs it as a word.
  - `cross_fields` in `multi_match` finds nothing in `_version` and `_source`; OpenSearch answers 400.
