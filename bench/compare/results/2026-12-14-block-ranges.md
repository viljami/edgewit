# Numeric sorts and date histograms by block min/max

Same setup as the [baseline](2026-12-13-baseline.md): 2,708,746 http_logs documents, Docker with 2 CPUs and 2 GiB per
server, OpenSearch 3.10.1 with `request_cache=false`, run with `--skip-ingest true --load 1,4,16`. The changes are
phase 5 of the plan:

- Every 1024 documents of a segment's whole-number column get their lowest and highest value, and whether one lacks
  the field. They are computed the first time a segment's column is used, then kept in memory (segments never change).
- Hits sorted first by a `long`, `date` or `integer` field read the blocks best bound first, and stop at the first
  block whose bound sorts after the last hit kept. A tie on the only sort key goes to the earlier document, so a
  later block with the same bound is skipped too. The total is still counted up to `track_total_hits`.
- A `histogram` or `date_histogram` puts a whole block whose values fall in one bucket into it without reading a
  value. That is the common case for logs, which arrive in time order.

The run right after this one had OpenSearch freshly restarted and cold (`match-all` 3.7 ms where it is usually 1.5),
so this table is the second run, with both servers warm.

| search | before ms ([block-max](2026-12-14-block-max.md)) | now ms | speedup | opensearch ms |
|---|---:|---:|---:|---:|
| desc-sort-timestamp | 129.9 | 3.1 | 41× | 20.5 |
| asc-sort-timestamp | 26.5 | 2.2 | 12× | 14.2 |
| desc-sort-size | 29.8 | 5.6 | 5.3× | 2.4 |
| asc-sort-size | 78.8 | 2.4 | 33× | 1.9 |
| match-with-sort | 134.1 | 4.3 | 31× | 18.5 |
| hourly-agg | 18.7 | 4.6 | 4.1× | 2.5 |

| clients | edgewit requests/s before | now | opensearch before | opensearch now |
|---:|---:|---:|---:|---:|
| 1 | 26.0 | 51.3 | 73.2 | 70.0 |
| 4 | 50.0 | 97.6 | 143.9 | 125.5 |
| 16 | 46.9 | 97.4 | 153.2 | 124.6 |

Edgewit now beats OpenSearch on timestamp sorts and on `match-with-sort`, by 4 to 6 times. The time left in the
mixed load is mostly `match-phrase-request` (114 ms vs 31), `wildcard-request-raw` (92 vs 8),
`hourly-agg-with-filter-and-metrics` and `match-request-and`. The full tables follow.

## Search latency (ms, one client)

| search | edgewit p50 | edgewit p90 | opensearch p50 | opensearch p90 | edgewit faster than opensearch (p50) | hits.total agree |
|---|---:|---:|---:|---:|---:|---|
| match-all | 2.58 | 3.52 | 1.76 | 2.40 | 0.68× | yes |
| term | 1.17 | 1.46 | 1.60 | 1.95 | 1.37× | yes |
| multi-term-filter | 4.01 | 5.01 | 2.20 | 2.65 | 0.55× | yes |
| range | 1.65 | 2.01 | 1.91 | 2.12 | 1.16× | yes |
| 200s-in-range | 3.53 | 3.85 | 3.08 | 3.63 | 0.87× | yes |
| 400s-in-range | 6.51 | 8.41 | 1.96 | 2.19 | 0.30× | yes |
| hourly-agg | 4.62 | 5.89 | 2.48 | 3.16 | 0.54× | yes |
| hourly-agg-with-filter-and-metrics | 88.17 | 92.82 | 105.47 | 118.71 | 1.20× | yes |
| status-terms-agg | 25.69 | 30.21 | 44.08 | 52.94 | 1.72× | yes |
| desc-sort-size | 5.61 | 7.18 | 2.39 | 2.92 | 0.43× | yes |
| asc-sort-size | 2.36 | 3.18 | 1.89 | 2.10 | 0.80× | yes |
| range-size | 10.86 | 12.63 | 2.06 | 2.41 | 0.19× | yes |
| desc-sort-timestamp | 3.14 | 3.74 | 20.53 | 26.39 | 6.54× | yes |
| asc-sort-timestamp | 2.18 | 2.98 | 14.16 | 16.08 | 6.48× | yes |
| match-request | 5.83 | 6.87 | 1.86 | 2.06 | 0.32× | yes |
| match-request-and | 22.52 | 27.02 | 12.66 | 14.96 | 0.56× | yes |
| match-phrase-request | 114.46 | 125.12 | 31.14 | 34.46 | 0.27× | yes |
| multi-match-request | 7.08 | 8.75 | 2.25 | 2.84 | 0.32× | yes |
| prefix-request | 2.11 | 2.96 | 1.68 | 1.93 | 0.80× | yes |
| wildcard-request-raw | 91.50 | 100.56 | 8.14 | 9.81 | 0.09× | yes |
| match-with-sort | 4.25 | 5.44 | 18.46 | 20.47 | 4.35× | yes |

## Mixed load (every search, round-robin)

| clients | server | requests/s | p50 ms | p99 ms | errors |
|---:|---|---:|---:|---:|---:|
| 1 | edgewit | 51.3 | 5.15 | 122.46 | 0 |
| 1 | opensearch | 70.0 | 2.82 | 120.28 | 0 |
| 4 | edgewit | 97.6 | 7.13 | 271.02 | 0 |
| 4 | opensearch | 125.5 | 2.82 | 294.60 | 0 |
| 16 | edgewit | 97.4 | 26.46 | 1267.68 | 0 |
| 16 | opensearch | 124.6 | 103.49 | 421.27 | 0 |
