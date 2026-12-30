# 0251. `distance_feature`, and `terms` with values from documents

Status: accepted. Spec §5. Next to ADR 0199 (shapes from documents), ADR 0233 (`rank_feature`) and ADR 0249 (`more_like_this`).

## Context

Two queries were still refused. `distance_feature` ranks documents by how near a date or a place is to an origin. A `terms` lookup takes its values from a field of a document, or of
every hit of a query, such as the users that somebody follows.

## Decision

- **`distance_feature` reads the column of the field** for each document that has a value: `boost * pivot / (pivot + distance)`, where the nearest value counts. Dates are counted in the unit of the field,
  and an origin such as `2024` is rounded up to the end of the year, as in OpenSearch. Distances on the map are Lucene's.
- **The server reads the values of a `terms` lookup before the search runs**, as it does for `indexed_shape`, `percolate` and `more_like_this`: a `GET` of the document, or a search of the index
  (`indexed_shapes::looked_up`), on whatever node they are and with the caller's rights. The values go into the request, which every shard then reads as an ordinary `terms`.
- **The query of a lookup may have lookups itself**; they are read first.
- **A lookup by query reads up to 10,000 hits**, and up to 65,536 when `index.max_result_window` of that index allows it. More are a 400, so that no filter misses a value silently.
- **An error of such a read is the error of the request**, not that of the `bool` around the query: a missing index is a 404. In `_msearch` it is the answer of its search only, and
  `_validate/query` answers 404 for a missing index. This now holds for `indexed_shape` and `percolate` too (`IndexError::of_read`).

## Where Edgewit differs

- `store: true` reads the `_source`, as Edgewit keeps no other copy of a field. OpenSearch reads the stored field, and answers 500 when the document has none.
- The limit of a lookup by query passes over `index.max_terms_count` of the index with the values; that of the index searched holds.
- A query in a lookup that its own index refuses is an `illegal_argument_exception` with OpenSearch's reason; OpenSearch wraps it in a `search_phase_execution_exception`. Both are 400.
- `value_type: bitmap` is refused with a 400 (done in ADR 0501).
- Lookups work in `_search`, `_msearch`, `_count`, `_explain`, `_validate/query`, `_delete_by_query` and `_update_by_query`, and are a 400 in a query that is saved or run elsewhere, such as `_reindex`.
- `_explain` has numbers of 24 bits, so a date in the explanation of `distance_feature` may be off by minutes. The score is not.
- `distance_feature` scores every document with a value, where OpenSearch skips those that cannot reach the first page.

## Checked

The compat tests, recorded on OpenSearch 3.10.1, and 300 more requests to both by hand.
