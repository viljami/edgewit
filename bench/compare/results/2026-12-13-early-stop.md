# Early stop, exact float casts, fewer allocations

Same setup as the [baseline](2026-12-13-baseline.md): 2,708,746 http_logs documents, Docker with 2 CPUs and 2 GiB per
server, one client, p50 of 50 runs, OpenSearch 3.10.1 with `request_cache=false` (measured again for this table).
Edgewit at c6c57fa (2.0.0-alpha.37).

Changes since [the first round](2026-12-13-streaming-scorers.md), found by profiling with `perf`:

- BM25 sums round to `f32` with a numeric cast instead of formatting and parsing text.
- A segment stops collecting once it holds its best hits and has counted past `track_total_hits`, when matches
  arrive in the sort's order (a `_doc` sort, or a score sort on a constant-score query).
- Number columns no longer box an iterator per document; ties on a single-key sort are dropped before their keys
  are built; bucket aggregations skip the key list for single-valued documents.

| search | baseline ms | round 1 ms | round 2 ms | speedup since baseline | opensearch ms | opensearch faster |
|---|---:|---:|---:|---:|---:|---:|
| match-all | 105.7 | 80.9 | 1.4 | 77× | 2.5 | 0.6× |
| term | 1.8 | 1.7 | 0.8 | 2× | 3.1 | 0.3× |
| multi-term-filter | 287.1 | 77.7 | 36.7 | 8× | 3.9 | 9.4× |
| range | 117.8 | 108.4 | 36.0 | 3× | 2.9 | 12.6× |
| 200s-in-range | 735.4 | 256.0 | 101.5 | 7× | 5.3 | 19.3× |
| 400s-in-range | 235.7 | 138.6 | 82.8 | 3× | 2.6 | 31.4× |
| hourly-agg | 222.7 | 232.2 | 135.4 | 2× | 3.5 | 38.5× |
| hourly-agg-with-filter-and-metrics | 617.0 | 638.7 | 405.8 | 2× | 89.0 | 4.6× |
| status-terms-agg | 209.7 | 222.3 | 117.3 | 2× | 37.7 | 3.1× |
| desc-sort-size | 303.4 | 111.8 | 58.4 | 5× | 2.5 | 22.9× |
| asc-sort-size | 303.0 | 145.0 | 64.5 | 5× | 1.5 | 42.1× |
| range-size | 100.0 | 112.8 | 48.2 | 2× | 1.8 | 27.5× |
| desc-sort-timestamp | 288.5 | 175.0 | 97.7 | 3× | 16.7 | 5.9× |
| asc-sort-timestamp | 193.7 | 113.3 | 63.1 | 3× | 11.4 | 5.5× |
| match-request | 759.8 | 430.6 | 74.1 | 10× | 1.7 | 42.6× |
| match-request-and | 395.5 | 137.3 | 98.6 | 4× | 13.6 | 7.2× |
| match-phrase-request | 260.9 | 216.4 | 120.1 | 2× | 40.1 | 3.0× |
| multi-match-request | 128.1 | 75.4 | 19.5 | 7× | 2.5 | 7.9× |
| prefix-request | 7.4 | 7.2 | 5.1 | 1× | 1.9 | 2.6× |
| wildcard-request-raw | 329.8 | 315.5 | 228.2 | 1× | 8.8 | 26.0× |
| match-with-sort | 826.2 | 531.0 | 129.2 | 6× | 15.2 | 8.5× |

What is left, by cause:

- **Every match visited:** `bool`, `match` with scoring and field sorts still score or read every matching document.
  Lucene skips them with block-max WAND and, for numeric sorts, with the points index.
- **Eager scorers:** `range` and the term-pattern queries build their whole list of matches before the first hit.
- **Aggregations:** a sorted-map lookup per document and bucket (#124).
