# 0290. `terms` that wait

Status: accepted. Spec §4. Extends ADR 0289.

## Context

A `terms` shows 10 buckets, and often has 1,000 values or more. What is inside was collected for every value: with three `terms` of 1,000 values in each other, a million documents took 1.3 s, where OpenSearch 3.10.1 takes 36 ms. OpenSearch waits (`collect_mode: breadth_first`, its default for a field with more values than `size`): it counts first, and collects what is inside only for the buckets that it shows.

## Decision

- **An outermost `terms` waits when it has at least twice as many values as it shows.** The search counts the documents of each value (ADR 0289) and remembers the documents that matched, a bit for each document of the segment. Then the shown buckets are known, and what is inside collects their documents alone.
- **The buckets are filled together, a block of documents at a time,** by the code that fills those of `children` and `parent`. Everything that works inside those works here.
- **It needs a search of one shard,** as another shard could change which buckets are shown, and an order by count or key.

It does not wait, and fills every bucket at once as before, with `missing`, `include`, `exclude` or `min_doc_count: 0`; for fields with several values in a document, numbers with fractions and numbers far apart; when an `auto_date_histogram` or a `sampler` is inside; and with `profile`. `collect_mode` is still read and changes nothing.

Nothing changes on disk, between nodes or in an answer.

## How it was compared

- 12 forms of `terms` around 13 aggregations, on one and four segments. A second, empty shard keeps the buckets from waiting, and the answer is the same (`aggs/late/tests.rs`).
- 13 of the 14 searches below give OpenSearch's answer, byte for byte. `percentiles` are estimates and differ in the last digits, as before.

## Consequences

A million documents, one shard, one segment, 1,000 keywords `k` and 1,000 numbers `n`, the best of 6 runs in ms:

| Inside the 10 most common `k` | OpenSearch 3.10.1 | Before | Now |
|---|---|---|---|
| `avg` of `n` | 28 | 60 | 10 |
| `histogram` of `n` | 29 | 95 | 10 |
| `cardinality` of `n` | 30 | 324 | 12 |
| `filter` | 28 | 115 | 13 |
| `percentiles` of `n` | 30 | 116 | 11 |
| `terms` of `n` | 35 | 65 | 11 |
| `terms` of `n`, `terms` of `k` in it | 35 | 1,322 | 17 |
| `avg` of `n`, 490 of `k` shown | 40 | 60 | 24 |

A search remembers 125 kB for each million documents of an index, for each `terms` that waits, and reads the field twice.
