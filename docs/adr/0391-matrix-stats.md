# 0391: `matrix_stats`

- Date: 2026-12-27

## Context

`matrix_stats` tells how the numbers of several fields spread, and for each two of them the covariance and the
correlation: whether answers get slower as they get larger. Edgewit had no aggregation that reads fields together, except
`weighted_avg`.

## Decision

- **Each field is read by an aggregation inside**, as the weights of a `weighted_avg` are (ADR 0156). Aliases, `missing`,
  masked fields, `nested` objects and buckets therefore work without code of their own.
- **The sums are kept as OpenSearch keeps them**: one pass, with the same formulas in the same order, for a document as for
  a shard. The numbers are the same to the last digit on one shard. A shard sends five sums for each field and one for
  each two fields.
- The fields come in the order of a Java `HashMap`, as in OpenSearch.
- As in OpenSearch: a document counts only when it has every field; `mode` makes one number of several, the average unless
  told otherwise; a field that the index does not have is passed over; `format` changes nothing; shards that do not have
  the same of the fields are a 400.

## Consequences

- **Differences.** When no document has the fields, Edgewit answers `"doc_count": 0`; OpenSearch 3.10.1 a 500 with a
  `null_pointer_exception`. The 500 for a `keyword` names the field and its type, not the Java object that reads it.
  Without `fields` OpenSearch fails with a `class_cast_exception`, and Edgewit answers as for an empty list.
- The memory of a bucket grows with the square of the number of fields, and counts against the limit for searches.
