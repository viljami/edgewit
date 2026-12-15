# Shared count, range blocks and sibling metrics

Same setup as the [baseline](2026-12-13-baseline.md): 2,708,746 http_logs documents, Docker with 2 CPUs and 2 GiB per
server, OpenSearch 3.10.1 with `request_cache=false`, run with `--skip-ingest true --load 1,4,16`. This is the second
of two runs, both servers warm. The changes aim at throughput under concurrent load:

- The count toward `track_total_hits` is shared by the shard's segments, as Lucene's is. A later segment stops as
  soon as it holds its hits, instead of counting its own 10,001 matches.
- Range filters, and term filters on numbers, skip 1024-document blocks whose values all fall outside the range
  (phase 5's min/max tables). They take blocks whose values all fall inside without reading them.
- Sibling metrics on the same field (`min`, `max`, `avg` of `size`) read and summarize each block once. Whole-number
  extremes and sums are exact without a per-value `f64` step.

The machine ran both servers faster than in the [previous run](2026-12-14-block-ranges.md) (OpenSearch's mixed load
went from 125 to 210 requests/s with the same build), so compare the two servers within this run.

| clients | edgewit requests/s | opensearch requests/s | edgewit p50 ms | opensearch p50 ms |
|---:|---:|---:|---:|---:|
| 1 | 74.1 | 101.2 | 2.30 | 1.84 |
| 4 | 152.2 | 199.8 | 4.04 | 1.98 |
| 16 | 151.8 | 210.4 | 8.27 | 78.26 |

One round of the 21 searches costs Edgewit about 276 ms of CPU and OpenSearch about 205. Phrase and wildcard searches
are 165 ms of Edgewit's: without them Edgewit needs about 111 ms against OpenSearch's 175. The ideas for those two
are in "Edgewit: faster phrase and wildcard searches". The full tables follow.

## Search latency (ms, one client)

| search | edgewit p50 | edgewit p90 | opensearch p50 | opensearch p90 | edgewit faster than opensearch (p50) | hits.total agree |
|---|---:|---:|---:|---:|---:|---|
| match-all | 0.43 | 0.48 | 1.35 | 1.45 | 3.16× | yes |
| term | 0.50 | 0.66 | 1.34 | 1.61 | 2.68× | yes |
| multi-term-filter | 1.91 | 2.63 | 1.43 | 1.58 | 0.75× | yes |
| range | 0.78 | 1.20 | 1.24 | 1.43 | 1.59× | yes |
| 200s-in-range | 1.50 | 1.60 | 1.99 | 2.30 | 1.33× | yes |
| 400s-in-range | 4.18 | 4.42 | 1.14 | 1.74 | 0.27× | yes |
| hourly-agg | 3.79 | 6.00 | 1.50 | 1.61 | 0.39× | yes |
| hourly-agg-with-filter-and-metrics | 42.01 | 46.75 | 82.18 | 89.93 | 1.96× | yes |
| status-terms-agg | 20.80 | 23.60 | 31.27 | 31.99 | 1.50× | yes |
| desc-sort-size | 3.69 | 4.56 | 1.13 | 1.27 | 0.31× | yes |
| asc-sort-size | 1.35 | 1.83 | 0.81 | 0.90 | 0.60× | yes |
| range-size | 1.82 | 1.92 | 1.24 | 1.40 | 0.68× | yes |
| desc-sort-timestamp | 1.76 | 2.00 | 13.14 | 13.82 | 7.44× | yes |
| asc-sort-timestamp | 1.11 | 1.42 | 8.19 | 8.47 | 7.35× | yes |
| match-request | 1.96 | 2.28 | 1.04 | 1.16 | 0.53× | yes |
| match-request-and | 15.86 | 17.11 | 9.37 | 10.51 | 0.59× | yes |
| match-phrase-request | 94.15 | 100.52 | 24.30 | 25.93 | 0.26× | yes |
| multi-match-request | 4.64 | 5.85 | 1.47 | 1.64 | 0.32× | yes |
| prefix-request | 0.87 | 1.11 | 1.10 | 1.26 | 1.26× | yes |
| wildcard-request-raw | 71.26 | 73.96 | 5.89 | 6.64 | 0.08× | yes |
| match-with-sort | 2.19 | 2.89 | 12.74 | 13.79 | 5.82× | yes |

## Mixed load (every search, round-robin)

| clients | server | requests/s | p50 ms | p99 ms | errors |
|---:|---|---:|---:|---:|---:|
| 1 | edgewit | 74.1 | 2.30 | 97.58 | 0 |
| 1 | opensearch | 101.2 | 1.84 | 82.73 | 0 |
| 4 | edgewit | 152.2 | 4.04 | 189.69 | 0 |
| 4 | opensearch | 199.8 | 1.98 | 180.13 | 0 |
| 16 | edgewit | 151.8 | 8.27 | 908.54 | 0 |
| 16 | opensearch | 210.4 | 78.26 | 274.46 | 0 |
