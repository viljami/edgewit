# 0282. Queries in nested aggregations

Status: accepted. Spec §4. Extends ADR 0277 and 0281.

## Context

The aggregations inside a `nested` run on columns, unless one of them is a `filter`, `filters` or `adjacency_matrix` that asks for words of a text or for objects in the objects, or one that reads a field of the document. Then all objects were read from `_source`: 4,600 to 9,200 ms on 1,000,899 objects.

## Decision

- **The query of a bucket is answered like a `nested` query,** by the same plan (ADR 0219, 0274, 0281). Where it asks for values only, each object is tested as before. With words or a `nested` query in it, the objects of a document are answered together, and the answer is kept for the next object.
- **Which segments can answer is known before the first document:** all documents tell their texts apart, and none has more than 64 objects. The others are read from `_source`, as before.
- **A field that is not of the objects has no value in them,** as in OpenSearch. Its column stays closed. `_id` and other metadata fields still read `_source`.

## How it was compared

- Seven aggregations on 390 random documents, over all and in the buckets of a `terms`, against reading `_source` (`aggs/objects/tests.rs`).
- Eight compat tests recorded on OpenSearch 3.10.1 (`nested_query/inside.rs`).

## Consequences

The median of 5 runs in ms, on 200,000 documents with 1,000,899 objects, and for the fourth row on the documents of ADR 0281:

| Inside `nested` | OpenSearch 3.10.1 | Reading `_source` | Now |
|---|---|---|---|
| `filter` by a `match`, with an `avg` | 49 | 9,208 | 118 |
| `filters` by a word and by a `prefix`, with an `avg` | 41 | 8,283 | 232 |
| `terms`, with a `filter` that excludes a word | 58 | 8,272 | 137 |
| `filter` by a part in a `range`, with an `avg` | 15 | 5,064 | 37 |
| `max` of a field of the document, beside an `avg` | 44 | 4,596 | 35 |

- `_source` was measured on the same build, with a `value_count` of `_id` beside each request, which makes it read the objects.
