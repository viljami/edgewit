# 0281. Objects in nested objects

Status: accepted. Spec §4 and §6. Extends ADR 0274, 0277 and 0280.

## Context

Since ADR 0277 the objects of a `nested` field are numbered through a segment, and each has its values. That holds for the parts in the items of an order too, but nothing told which parts are in which item. So a `nested` query inside another one, a `nested` aggregation inside another one and a `reverse_nested` back to the items read both from `_source`: on 100,000 documents with 874,942 objects 430 to 4,300 ms for a query and 5,700 to 6,500 ms for an aggregation. A `nested` query with the `path` of the parts did so as well.

## Decision

- **Each object tells how many objects are in it.** The objects of a `nested` field count as values of the object around them, in the column that already holds how many values each object has. It is written whenever there is one, so its absence tells an older document from one without parts.
- **From that, the first part of each item is kept in memory** once a search asks, in the same way as the first item of each document. Steps over several `nested` fields are joined into one.
- **A `nested` query inside another is a plan of its own** on the inner objects: which of them match, then which of the outer ones have one of these. Its scores are joined by `score_mode`, and serve the outer query like those of any clause.
- **Aggregations and sorts take the same steps,** down to the parts, back to the items, and on to the documents.
- **Positions tell the texts of the innermost objects apart,** as ADR 0274 did for objects that have none around them. Their words are counted over the whole shard, so scores are those of OpenSearch on large shards too.
- **`_source` is still read, as before,** where a document was written before this version, has more than 64 objects of a field, or gives one by a dotted name outside of the object around it; for users with hidden or masked fields; and for a `filter` aggregation whose query has a `nested` query or text in it.
- **A role that only leaves out documents** gets the columns too. Until 19.16.0 its searches on `nested` objects always read `_source`.

## How it was compared

- Seven queries on inner objects in five score modes, alone and in four kinds of `bool`, four sorts and fourteen aggregations, on random documents, against reading `_source` (`search/nested/tests/inside.rs`, `aggs/objects/tests.rs`).
- Compat tests recorded on OpenSearch 3.10.1 (`nested_query/inside.rs`).
- The requests below give the hits, scores and buckets of OpenSearch.

## Consequences

100,000 documents with 249,924 objects and 625,018 in these, one shard, one segment, the median of 5 runs in ms:

| Request | OpenSearch 3.10.1 | Before | Now |
|---|---|---|---|
| parts by `term` and `range` | 6 | 1,149 | 29 |
| items by a `term`, and a part in a `range` | 5 | 841 | 21 |
| items by a `term`, and a part by `term` and `range` | 3 | 436 | 13 |
| items with any part | 28 | 4,314 | 67 |
| items without parts | 8 | 4,092 | 31 |
| items by a `term`, and a part by words and a `range` | 5 | 938 | 30 |
| parts by a word and a `range` | 7 | 3,953 | 88 |
| sort by the sum of the parts of some items | 6 | 613 | 22 |
| `terms` of the parts in items, with an `avg` | 49 | 5,751 | 26 |
| `terms` of the items, with an `avg` of their parts | 37 | 5,952 | 20 |
| `terms` of the parts, with an `avg` of the items around | 70 | 6,466 | 40 |

- The index of these documents takes 22.9 MB instead of 21.7.
- Documents written before this version need to be written again to be fast: `POST /{index}/_update_by_query`. Until then, an aggregation with the `path` of the parts alone, which 19.15.0 answered from columns, reads `_source` again: it could count a part that is in no item.
