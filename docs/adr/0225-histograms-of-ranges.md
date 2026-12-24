# 0225. Histograms of ranges, with bounds, order and offset

Status: accepted. Spec §4 (field types) and §5 (aggregations). Continues ADR 0224.

## Context

A histogram of a `date_range` answers "how many rooms are booked in each hour": a booking counts in every hour that it touches. ADR 0224
left it out. It needs `hard_bounds`, because one booking without an end has more buckets than a node has memory. `hard_bounds`, `order` and
the `offset` of `date_histogram` were refused on every field, and the parts of a request that OpenSearch refuses, such as bounds that are not
numbers, were taken and ignored in several places.

## Decision

- **One walk gives the keys of a document** (`aggs::histogram::keys`), for numbers, dates and ranges alike. A bucket counts a document
  once, however many of its ranges are in it.
- **The ends of a segment's ranges are read once**, when one document in 64 has asked for its own, and kept for the search
  (24 bytes for each distinct range, counted by the memory limit). Reading each document's text took 2.3 s in the first row below.
- **`hard_bounds` cut before buckets are made.** A range is narrowed to the bounds first, so a range without an end costs as many buckets
  as the bounds have.
- **Too many buckets fail before the first is made.** The number of buckets of a range is known from its ends. When they need more
  memory than the node may use, the search fails with the `circuit_breaking_exception` that OpenSearch has for this.
- **Rounding has one place** (`aggs::calendar::Rounding`): the interval, the offset and the time zone. Collecting, filling gaps,
  `top_hits` and `composite` use it.
- **`order` has one parser** (`aggs::order`) for `terms`, `multi_terms` and the histograms. The buckets that `min_doc_count: 0` adds take
  part: an empty one has the minimum ∞, the maximum -∞ and no average, as in OpenSearch.
- **What OpenSearch refuses is a 400**: bounds of other types or in the wrong order, `extended_bounds` wider than `hard_bounds`, an
  empty `order`, and parameters that a source of `composite` does not have. This is the breaking part.

## Checked

11 compat tests, recorded on OpenSearch 3.10.1, compare 7 kinds of fields, bounds, offsets, zones and orders. One million documents with
distinct ranges, release build, one shard, fastest of five:

| Histogram | Edgewit | OpenSearch |
|---|---|---|
| numbers, 1,003 buckets | 622 ms | 118 ms |
| the same, `hard_bounds` around a fifth of them | 344 ms | 82 ms |
| dates by day, 368 buckets | 516 ms | 205 ms |
| dates by day in Helsinki | 1.0 s | 0.6 s |
| dates by hour, 8,832 buckets, 37 million counts | 3.2 s | 8.4 s |

`hard_bounds` on a million plain numbers take 37 ms (OpenSearch 33 ms).

## Consequences

- Nothing on disk changes.
- **Documented divergences** (spec §4 and §5):
  - A range without an end and without `hard_bounds` is a 429 at once. OpenSearch 3.10.1 did not answer again until it was
    restarted.
  - `hard_bounds` with only `min` or only `max` work on dates. OpenSearch fails with a `null_pointer_exception` when the query finds every
    document.
  - A bound in quotes for a number with a `format` is a 400 that names the text. OpenSearch answers with a `runtime_exception`.
