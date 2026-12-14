# Lazy, seekable scorers

Same setup as the [baseline](2026-12-13-baseline.md): 2,708,746 http_logs documents, Docker with 2 CPUs and 2 GiB per
server, OpenSearch 3.10.1 with `request_cache=false`, run with `--skip-ingest true --load 1,4,16`. The changes are
phase 3 of the plan:

- Range and term filters on numbers and dates read their column lazily, 4096 documents at a time, instead of the
  whole segment before the first match. When a conjunction seeks past the block, the scan checks the target's own
  value first. If that misses, it reads a small block that grows.
- `bool` finds its matches one at a time rather than gathering them all up front. A `bool` whose scoring clauses
  all score constantly (ranges, numeric terms, filters) is recognised as constant-score, so the hits collector
  stops once it holds its hits and has counted `track_total_hits` matches.
- `match` and other BM25 queries score straight from the postings. With `operator: and` (or a
  `minimum_should_match` of every clause), the clauses leapfrog to each other's documents instead of reading and
  sorting every posting of each.
- Per-segment text length statistics are computed once per segment, not on every query.

| search | before ms ([aggregations round](2026-12-14-columnar-aggregations.md)) | now ms | speedup | opensearch ms |
|---|---:|---:|---:|---:|
| multi-term-filter | 25.6 | 3.8 | 6.8× | 1.8 |
| range | 10.4 | 2.0 | 5.2× | 1.6 |
| 200s-in-range | 67.6 | 3.7 | 18× | 3.0 |
| 400s-in-range | 15.8 | 6.3 | 2.5× | 1.5 |
| range-size | 24.8 | 9.8 | 2.5× | 1.8 |
| match-request-and | 123.4 | 22.3 | 5.5× | 14.5 |
| multi-match-request | 22.4 | 9.8 | 2.3× | 2.2 |

| clients | edgewit requests/s before | now | opensearch |
|---:|---:|---:|---:|
| 1 | 18.2 | 19.5 | 54.7 |
| 4 | 32.8 | 40.9 | 116.9 |
| 16 | 36.3 | 40.4 | 123.7 |

The time left in the mixed load is mostly in five searches: a single common term (`match-request`, 2.4M matches,
scored one by one), phrases, wildcards and numeric sorts. Block-max WAND (phase 4) and per-block min/max (phase 5)
are the next steps for those. The full tables follow.

## Search latency (ms, one client)

| search | edgewit p50 | edgewit p90 | opensearch p50 | opensearch p90 | edgewit faster than opensearch (p50) | hits.total agree |
|---|---:|---:|---:|---:|---:|---|
| match-all | 2.17 | 2.79 | 1.50 | 1.64 | 0.69× | yes |
| term | 0.96 | 1.21 | 1.43 | 1.55 | 1.48× | yes |
| multi-term-filter | 3.78 | 4.73 | 1.83 | 2.12 | 0.48× | yes |
| range | 2.01 | 2.69 | 1.56 | 1.77 | 0.78× | yes |
| 200s-in-range | 3.71 | 4.91 | 2.97 | 3.29 | 0.80× | yes |
| 400s-in-range | 6.31 | 7.40 | 1.54 | 1.78 | 0.24× | yes |
| hourly-agg | 20.36 | 26.33 | 2.33 | 2.76 | 0.11× | yes |
| hourly-agg-with-filter-and-metrics | 94.72 | 111.21 | 139.29 | 185.65 | 1.47× | yes |
| status-terms-agg | 30.84 | 36.30 | 77.48 | 122.55 | 2.51× | yes |
| desc-sort-size | 30.46 | 38.02 | 1.72 | 2.19 | 0.06× | yes |
| asc-sort-size | 75.38 | 88.10 | 1.32 | 1.55 | 0.02× | yes |
| range-size | 9.75 | 11.34 | 1.82 | 2.01 | 0.19× | yes |
| desc-sort-timestamp | 119.09 | 168.09 | 21.59 | 24.47 | 0.18× | yes |
| asc-sort-timestamp | 26.35 | 44.15 | 13.08 | 16.10 | 0.50× | yes |
| match-request | 84.01 | 109.43 | 1.48 | 1.65 | 0.02× | yes |
| match-request-and | 22.34 | 27.51 | 14.50 | 14.90 | 0.65× | yes |
| match-phrase-request | 143.33 | 171.69 | 37.02 | 48.36 | 0.26× | yes |
| multi-match-request | 9.78 | 14.20 | 2.18 | 2.52 | 0.22× | yes |
| prefix-request | 2.60 | 3.13 | 1.75 | 2.07 | 0.67× | yes |
| wildcard-request-raw | 99.28 | 120.64 | 10.18 | 10.80 | 0.10× | yes |
| match-with-sort | 150.76 | 210.14 | 16.49 | 21.57 | 0.11× | yes |

## Mixed load (every search, round-robin)

| clients | server | requests/s | p50 ms | p99 ms | errors |
|---:|---|---:|---:|---:|---:|
| 1 | edgewit | 19.5 | 25.81 | 212.19 | 0 |
| 1 | opensearch | 54.7 | 2.76 | 183.24 | 0 |
| 4 | edgewit | 40.9 | 54.16 | 376.63 | 0 |
| 4 | opensearch | 116.9 | 3.10 | 322.85 | 0 |
| 16 | edgewit | 40.4 | 193.48 | 1660.26 | 0 |
| 16 | opensearch | 123.7 | 104.13 | 471.59 | 0 |
