# 0037. Counting aggregations without the query

Status: accepted. Measurements: `bench/compare/results/2026-12-19-three-way.md`.

## Context

After ADR 0036, Edgewit was slower than OpenSearch on one search of the comparison: an hourly `date_histogram` over
every document (3.1 against 2.3 ms on unmerged segments). The `terms` aggregation on `status` was ahead, but slow
for what it does (20 ms for 2.7 million documents). `perf` on the release build showed:

- **Histogram:** 12% copying document ids. With no query, tantivy's `AllScorer` filled a buffer of 64 ids at a time
  and the collector copied them into its block of 1,024. Most of the aggregation's own time went to grouping each
  block's ids into the 128-document spans that can go to a bucket whole, testing every neighbouring pair.
- **Terms:** three passes over every block: read each value as an `Option`, turn each into a slot with a test of
  the last slot's range, then count per slot. The status codes alternate between `200` and `304`, so the range test
  mispredicted on about every other document.

## Decision

- **No query, no scorer.** When a search's query is `match_all` and it keeps no hits, the aggregations take each
  segment's documents by number, a block of 1,024 at a time, leaving out deleted ones. The count of matches is the
  same, as are the blocks, so every sum comes out the same.
- **Find span edges by search.** The documents of a block are sorted, so the end of each span's run is found by a
  binary search instead of a test per document.
- **Count in one pass.** A bucket aggregation without sub-aggregations over a whole-number column with a value in
  every document reads the block's values as plain numbers and counts each in its slot directly. A `terms` value is
  its own slot index, so it skips the range test. A value outside the segment's slots gives the block back to the
  general path, which handles it as before.

## Consequences

- `match_all` aggregations no longer pay for a scorer or a copy per document. A search that keeps hits still runs
  the query, as the hits need it.
- The one-pass count applies only to a column with exactly one value per document; sparse and multi-valued columns
  keep the general path.
