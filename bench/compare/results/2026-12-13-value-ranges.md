# Value-range lookups for ranges and numeric sorts

Same setup as the [baseline](2026-12-13-baseline.md): 2,708,746 http_logs documents, Docker with 2 CPUs and 2 GiB per
server, one client, p50 of 50 runs, OpenSearch 3.10.1 with `request_cache=false` (measured again for this table).
Edgewit at e96f7de (2.0.0-alpha.38).

Changes since [round 2](2026-12-13-early-stop.md):

- `range` and numeric `term`/`terms` find documents through tantivy's column value-range lookup.
- Numeric sorts skip blocks of 4096 documents through the same lookup once their hits are full.
- `prefix` and `wildcard` collect matches into a bit set.

| search | baseline ms | round 2 ms | round 3 ms | speedup since baseline | opensearch ms | opensearch faster |
|---|---:|---:|---:|---:|---:|---:|
| match-all | 105.7 | 1.4 | 2.6 | 41× | 2.9 | 0.9× |
| term | 1.8 | 0.8 | 1.1 | 2× | 3.3 | 0.3× |
| multi-term-filter | 287.1 | 36.7 | 23.7 | 12× | 5.0 | 4.7× |
| range | 117.8 | 36.0 | 11.3 | 10× | 3.3 | 3.5× |
| 200s-in-range | 735.4 | 101.5 | 61.7 | 12× | 5.0 | 12.2× |
| 400s-in-range | 235.7 | 82.8 | 13.9 | 17× | 3.2 | 4.4× |
| hourly-agg | 222.7 | 135.4 | 143.0 | 2× | 4.6 | 31.4× |
| hourly-agg-with-filter-and-metrics | 617.0 | 405.8 | 387.1 | 2× | 96.8 | 4.0× |
| status-terms-agg | 209.7 | 117.3 | 135.5 | 2× | 36.2 | 3.7× |
| desc-sort-size | 303.4 | 58.4 | 29.6 | 10× | 3.2 | 9.2× |
| asc-sort-size | 303.0 | 64.5 | 75.5 | 4× | 2.4 | 32.0× |
| range-size | 100.0 | 48.2 | 21.1 | 5× | 2.7 | 7.9× |
| desc-sort-timestamp | 288.5 | 97.7 | 93.9 | 3× | 16.3 | 5.8× |
| asc-sort-timestamp | 193.7 | 63.1 | 21.0 | 9× | 11.5 | 1.8× |
| match-request | 759.8 | 74.1 | 74.0 | 10× | 2.0 | 37.8× |
| match-request-and | 395.5 | 98.6 | 103.5 | 4× | 12.0 | 8.6× |
| match-phrase-request | 260.9 | 120.1 | 119.0 | 2× | 30.1 | 4.0× |
| multi-match-request | 128.1 | 19.5 | 19.2 | 7× | 2.5 | 7.5× |
| prefix-request | 7.4 | 5.1 | 1.8 | 4× | 1.9 | 1.0× |
| wildcard-request-raw | 329.8 | 228.2 | 72.6 | 5× | 14.2 | 5.1× |
| match-with-sort | 826.2 | 129.2 | 129.1 | 6× | 15.1 | 8.6× |

What is left, by cause:

- **Aggregations** (`hourly-agg`, `status-terms-agg`): per-document work spread over value reads, bucket lookups and
  allocations; a hash map for buckets measured slower. Closing the gap needs columnar, per-segment collection (#124).
- **Scored text** (`match-request`, `match-with-sort`): every match is scored; Lucene skips with block-max WAND.
- **`bool` with scored clauses** (`200s-in-range`): the `match` on `status` scores every document in the range.
- **Descending timestamp sort:** documents arrive oldest first, so every block can still beat the kept hits.
