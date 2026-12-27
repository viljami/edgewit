# 0277. Columns of nested objects

Status: accepted. Spec §4. Extends ADR 0117 and 0219.

## Context

A column holds the values of all objects of a document, one after the other, but not whose they are. So the `nested` aggregation read the objects of each document from `_source`, a block of 1,024 documents at a time, into an index in memory. `terms` with an `avg` over 1,000,899 objects took 4,100 ms. OpenSearch 3.10.1, where each object is a document with columns of its own, took 55 ms.

## Decision

- **Each document tells how many objects each `nested` field has,** in a column of its own, 0 included. Where its objects do not have one value each of a field, it also tells how many each has. Most documents need the first number only.
- **The objects of a segment are numbered through.** The values of a column are then those of the objects in order, so the column serves as one of objects: only which values are whose is made anew, when a search first asks, and kept (at most an eighth of `indices.breaker.request.limit` for the objects, and as much for the values).
- **The aggregations inside run on these columns** as they do on documents, once a segment and not once a block. The queries of `filter`, `filters` and `adjacency_matrix` are tested on the columns too, and `reverse_nested` leads back to the documents.
- **`_source` is still read, as before,** in a segment with a document written before 19.15.0 or with a value that a dotted name puts outside of all objects, for aggregations that read a field outside of the objects or lead to objects in them, for queries of text, and for users who do not see every field.

## How it was compared

- 31 kinds of aggregations on 400 random documents in three segments, some written again or deleted: over all, in the buckets of a `terms` and in a `filter`. They give what reading `_source` gives (`aggs/objects/tests.rs`).
- The compat tests for `nested` aggregations, recorded on OpenSearch 3.10.1, and the ten requests below.

## Consequences

200,000 documents with 1,000,899 objects, one shard, one segment, the median of 5 runs in ms:

| Inside `nested` | OpenSearch 3.10.1 | Now |
|---|---|---|
| `terms` | 25 | 13 |
| `terms` with an `avg` | 55 | 21 |
| `stats` | 35 | 13 |
| `terms` with a `reverse_nested` | 72 | 69 |
| `filter` with an `avg` | 30 | 38 |
| `filter` by a range, with `terms` | 40 | 57 |
| `histogram` with a `cardinality` | 54 | 154 |
| `terms`, in the buckets of a `histogram` of documents | 67 | 18 |

- Before, `terms` with an `avg` took 4,100 ms, `terms` with a `reverse_nested` 3,890, and `filter` with an `avg` 4,377.
- Documents written before 19.15.0 need to be written again to be fast: `POST /{index}/_update_by_query`.
