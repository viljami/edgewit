# 0031. Search speed after the three-way comparison

Status: accepted. Spec §9 M15. Measurements: `bench/compare/results/2026-12-18-quickwit-baseline.md` and
`bench/compare/results/2026-12-18-quickwit-after.md`.

## Context

M15 compares Edgewit with OpenSearch 3.10.1 and Quickwit 0.9.3 on the same 2.7 million http_logs documents and the
same 21 searches (`edgewit-bench compare`, `docs/benchmarks.md`). Edgewit served the most requests per second at
every load, but a single client found it slower than OpenSearch on ten of the 21 searches. Profiles of a release
build (`perf` on the local binary, one search repeated) showed where the time went in the ones below:

| search | Edgewit p50 | OpenSearch p50 | where Edgewit spent it |
|---|---:|---:|---|
| `400s-in-range` | 4.2 ms | 1.4 ms | 77% scanning the `status` column for the 28 documents with 400 |
| `multi-match-request` | 5.0 ms | 1.0 ms | `dis_max` scoring and sorting every match of both fields, though `request.raw` matched none |
| `wildcard-request-raw` | 17.5 ms | 7.3 ms | 61% streaming the inverted index's term dictionary (an FST) for `request.raw` |
| `multi-term-filter` | 1.9 ms | 1.5 ms | the `status: 200` filter scanning its column |
| `hourly-agg-with-filter-and-metrics` | 55 ms | 131 ms | the `status` scan, a list of 2.4 million matches, a sort per block, and every timestamp read |
| `hourly-agg` | 4.2 ms | 2.1 ms | 37% copying 2.7 million matching ids into a list before aggregating |

## Decision

- **A number `term` or `terms` uses postings.** tantivy indexes every number of a JSON field in its inverted index,
  an integral float as the same `i64` term as the integer. So a `term` on a whole number of a numeric field is a
  `TermQuery` on `_fields` (several values a `TermSetQuery`), which finds exactly the documents the column test
  found, and a conjunction can lead with it and skip through it. Fractional values, dates, booleans and ranges
  still scan the column (ADR 0008).
- **`dis_max` prunes through its only matching clause.** When one clause has documents in a segment, a document's
  score is that clause's (`max + 0 × tie_breaker`), so the clause's own `for_each_pruning` runs, block-max skipping
  included. Otherwise every clause is scored and merged as before.
- **Keyword patterns read the column's dictionary.** `wildcard` and `prefix` on a keyword with a column stream that
  column's own dictionary (an sstable of one field's keywords) instead of the inverted index's FST. Up to 64
  matching keywords whose postings cover at most a sixteenth of the segment are read as postings; anything bigger
  walks the column as before (ADR 0011).
- **Aggregations collect as the query matches.** The `Matching` collector, which built a list of every matching
  document per segment, is replaced by `aggs::Aggregating`: each segment's matches go to the states a block of
  1024 at a time, in the same blocks and order, so sums, digests and bucket order come out the same, and memory
  holds one block instead of 4 bytes per match. It relies on tantivy's single-threaded executor visiting segments
  in order, which Edgewit uses.
- **A block of matches skips reading a bucketed value when its spans say so.** A block whose documents lie in
  column spans (1024 documents each) that all fall in one `histogram` or `date_histogram` bucket goes to that
  bucket without reading the values, also when the block is a filtered, sparse one. A block of a `terms` (or other
  bucket) aggregation without sub-aggregations is counted per slot first, and a block whose slots already rise with
  the doc ids, as timestamps mostly do, passes its runs to the sub-aggregations without sorting.

## Consequences

- In the run after the change (`bench/compare/results/2026-12-18-quickwit-after.md`) Edgewit took 0.77 ms for
  `400s-in-range` (was 4.16), 4.26 ms for the wildcard (17.51), 2.78 ms for `multi_match` (5.02, still behind
  OpenSearch's 2.15 there) and 24.3 ms for the filtered hourly aggregation (54.9), and served 385 requests a second
  at 16 clients instead of 248. Searches that do not use these paths are unchanged.
- An aggregation's memory no longer grows with the number of matches (ADR 0009's list of ids per segment is gone).
- Running segments in parallel (tantivy's multi-threaded executor) would break `Aggregating`'s order, and with it
  exact sums; it needs per-segment states merged in segment order first.
- Ingest is still slower than OpenSearch's on this corpus (about 49,000 against 61,000 documents a second on two
  CPUs); that is the next place to look.
