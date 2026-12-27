# 0368: Texts of very large numbers

- Date: 2026-12-27

## Context

Aggregations over an `unsigned_long` lacked OpenSearch's texts (`value_as_string`, `key_as_string`), a pattern wrote digits
that a double does not tell apart, and a `histogram` over numbers above 2^53 failed with `too_many_buckets_exception`,
because its steps between two buckets never met the next one.

## Decision

- A number worked out from an `unsigned_long` has Java's text of a double beside it; `stats` have a number there, as in
  OpenSearch.
- A pattern such as `0.0` writes the shortest digits that tell the double from its neighbors, and then zeros, as Java does.
- The empty buckets of a `histogram` go on from the key of each bucket with documents. An interval that is lost in the
  precision of a key is OpenSearch's 400, `Failed to advance histogram bucket key`.

## Consequences

- `cardinality` of an `unsigned_long` stays exact below its threshold; OpenSearch 3.10.1 counts numbers that are the same
  double once.
- A `range` with a bound such as `5.5` over whole numbers counts 5, where OpenSearch 3.10.1 cuts the bound to 5 and leaves it
  out, and refuses such a bound, or one out of range, over an `unsigned_long`.
