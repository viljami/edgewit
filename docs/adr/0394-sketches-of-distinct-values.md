# 0394: Sketches of distinct values: the field type `hll` and `cardinality` in rollup jobs

- Date: 2026-12-27
- Changes: [ADR 0393](0393-rollup-jobs-like-opensearch.md)

## Context

Distinct counts do not add up: a visitor of two hours is one visitor of the day. OpenSearch 3.10 therefore lets a rollup
job keep a HyperLogLog++ sketch of the values, in a field of the type `hll`, and merges the sketches when a search asks
for a `cardinality`. Edgewit refused the metric and did not know the type.

## Decision

- **The stored form is OpenSearch's, byte for byte.** `edgewit-core::sketch` reads and writes it: the precision, then up to
  the switch point one 32-bit code for each hash, and past it one byte for each register. A rolled-up document can be copied
  from one system to the other, and four sketches of OpenSearch's own rollup jobs are among the tests.
- **Numbers are hashed as OpenSearch hashes them.** `cardinality` had used murmur3's finalizer; OpenSearch uses
  its `BitMixer.mix64`, another one. Nothing stored depended on it. Estimates of numbers past the limit change within the
  error that they always had.
- **An `hll` field is a column of Base64 texts without terms.** It takes one sketch for each document, of the
  mapping's `precision` (4 to 18, 14 by default). Only `cardinality`, `value_count`, `missing`, `terms` and `exists`
  read it; queries for values, sorts and `docvalue_fields` are refused as in OpenSearch.
- **`cardinality` has a third way to count.** Besides values and registers it holds codes, which are counted by linear
  counting as OpenSearch counts them. Sketches of two precisions do not merge: the search fails with OpenSearch's message.
- **A rollup job asks the aggregation for its sketch** under a hidden name, and writes what it gets to `<field>.hll`. The
  search of a target reads that field. A job on another job's target must have the same `precision_threshold`.

## Differences that stay

- Past the switch point the estimate is that of Ertl's estimator (ADR 0020).
- A refused document's error shows the text of the sketch, and leaves out the Java causes of a text that is no Base64.
- `fields` shows the sketch as it was given; OpenSearch answers with a 500.
- A job may keep the distinct values of two fields of the same object, which fails in OpenSearch 3.10.1. One of a
  `geo_point` is refused.
- A job on a rollup index may have the interval of its source, or one that is no multiple of it. OpenSearch refuses both.

## Consequences

- A default sketch takes up to 16 KB for each summary, and a third more in `_source`. With `precision_threshold: 100` it
  is 1 KB, with an error of about 3%.
- A job with the metric needs every node of a cluster on release 25.1. Until all are, `cardinality` over more than 3,072
  numbers can count too many, because older nodes hash numbers in another way.
