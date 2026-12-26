# 0289. `terms` that only count

Status: accepted. Spec §4. Extends ADR 0037.

## Context

A `terms` of 1,000 keywords in each of 1,000 numbers has 632,000 different pairs in a million documents. The answer shows 100 of them. Edgewit made a bucket and a key for every pair while it collected, and took 572 ms where OpenSearch 3.10.1 takes 32. OpenSearch counts by ordinal and makes the keys of the buckets it shows.

## Decision

- **A `terms` inside another aggregation, with nothing inside itself, only counts while the shard is searched.** Each bucket above keeps the number that the value has in its segment, once per document, and from as many documents as the segment has values on, a count for each value. That is at most 4 bytes for each document or value, instead of a bucket and a key.
- **The buckets are made when the shard's search is over.** With several segments, the values that were found get a number for the whole shard first, in the order of their keys, so that each is read once per segment and not once per bucket.
- **When the search has one shard, only the buckets that are shown are made.** The others are left as a sum for `sum_other_doc_count`. With several shards all are made, because a bucket that is small on one shard may be large on the next. Edgewit stays exact there, where OpenSearch counts the first `shard_size` of each shard.
- **When everything inside a bucket only counts, documents go to their buckets one after another** instead of being sorted into groups by the block.

It holds for keywords, and for whole numbers, dates and booleans with one value in a document that are close together. `missing`, `include` and `exclude`, numbers with fractions and numbers far apart make their buckets at once, as before. Below an `auto_date_histogram` or a `variable_width_histogram`, which join buckets afterwards, and with `min_doc_count: 0`, no bucket is left out.

Nothing changes on disk, between nodes or in an answer.

## How it was compared

- 21 forms of `terms` in ten aggregations, on one and four segments, one and two shards, against the same `terms` with a metric inside, which makes its buckets at once (`aggs/leaves/tests.rs`).
- The seven searches below give OpenSearch's answer, byte for byte.

## Consequences

A million documents, one shard, one segment, 1,000 keywords `k` and 1,000 numbers `n`, the best of 6 runs in ms:

| Request | OpenSearch 3.10.1 | Before | Now |
|---|---|---|---|
| `n` in `k` | 32 | 572 | 65 |
| `n` in `k`, ordered by key | 33 | 590 | 58 |
| `k` in `n` | 30 | 681 | 65 |
| `k` in `k` | 28 | 88 | 30 |
| `k` in a `histogram` of `n` | 114 | 88 | 31 |
| `n` in `k`, all 1,000 of `k` shown | 2,040 | 653 | 88 |
| `k` in `n` in `k` | 36 | 1,288 | 1,328 |

The last one is as slow as before: the `terms` in the middle has something inside and makes all its buckets. OpenSearch collects the inner levels only for the outer buckets that it shows.
