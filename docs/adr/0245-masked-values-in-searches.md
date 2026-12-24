# 0245. Aggregations, sorts and queries on masked fields

Status: accepted. Spec §6. Changes ADR 0040.

## Context

`masked_fields` (ADR 0040) masked what a user reads in `_source`. Two things were left:

- An aggregation or a sort on a masked field got a 403, as the indexed values were not masked.
- A query found documents by the real value. ADR 0040 took this for OpenSearch's behavior. It is not, and it tells the
  value: a `range` query halves the values left with each try, so 20 searches find one in a million.

OpenSearch 3.10.1 with its security plugin, asked as a user whose role masks `r` with `/[0-9]/::*`, for documents with
`x1`, `x2`, `y1` and `y2`:

| Request | Answer |
|---|---|
| `terms`, `composite`, `cardinality`, `value_count`, `missing`, `rare_terms` on `r` | counts masks: `x*` 2, `y*` 2 |
| `include` and `exclude` | read the masks |
| sort on `r` | shows the masks, in the order of the real values |
| `term`, `terms`, `range`, `prefix`, `wildcard`, `regexp`, `fuzzy`, `match` and `query_string` on `r` | no documents, neither for `x1` nor for `x*` |
| `exists` on `r` | the documents with a value |
| anything on a masked number, date or boolean | 500 `illegal_state_exception` |

## Decision

- **Masks are made where the values are read.** The column of a masked keyword gives masked texts, and does not give
  its ordinals, which are in the order of the real values. So each way to count, merge, order or page works on masks, on
  each shard, and nodes send each other nothing else. Up to 65,536 masked texts of a segment are kept while it is read.
- **Aggregations with masks:** `terms`, `rare_terms`, `multi_terms`, `composite`, `cardinality`, `value_count` and
  `missing` on `keyword` fields, below any other one, and what SQL and PPL make of them.
- **Sorts** on `keyword` fields, also in `nested` objects and in `top_hits`, with `search_after`, scrolls and points in
  time.
- **In a cluster that is being upgraded,** a node older than 16.0 would send real values, so aggregations and sorts on masked
  fields are refused until every node runs it. Queries on such a node still read real values.
- **Queries do not see masked fields** of any type, as if they were not mapped, except `exists`. The same goes for
  `filter` aggregations, filters of `nested` sorts, `_count`, `_delete_by_query` and SQL's `WHERE`. A `flat_object` with
  a masked field in it is not searched at all, as its values are found together.
- The `dls` query of a role still reads the real values. A user cannot change it.

## Divergences

- Hits sort by their masks. OpenSearch keeps the order of the real values within a segment, which tells how they
  compare, and merges segments and shards by mask.
- Still a 403: other aggregations on a masked field, `top_hits` in the buckets of one, every aggregation and sort on a
  masked field that is no `keyword` (OpenSearch: 500), `collapse`, suggesters, sorts of `inner_hits`, scripts and
  `explain`.
- An `alias` of a masked field is not there for the user: aggregations have no buckets and a sort is a 400. OpenSearch
  answers with the masks.
- `value_count` counts two values of one document with the same mask once.
- `exists` finds the documents with a masked `text` or `date`. OpenSearch finds none.
- A `dls` query on a field that the same role masks finds its documents. In OpenSearch it finds none, so the user sees
  an empty index.

## Consequences

- A user who searched a masked field by its real value finds nothing now. This is a breaking change. A role that has to
  allow it can leave the field unmasked.
