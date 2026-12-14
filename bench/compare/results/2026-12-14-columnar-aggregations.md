# Aggregations by slot and by block

Same setup as the [baseline](2026-12-13-baseline.md): 2,708,746 http_logs documents, Docker with 2 CPUs and 2 GiB per
server, OpenSearch 3.10.1 with `request_cache=false`, run with `--skip-ingest true --load 1,4,16`. The changes are
phase 2 of the plan:

- A bucket aggregation maps each value to a slot in its segment: a keyword's ordinal, or a number's bucket index
  counted from the segment's smallest value. A per-segment cache from slot to bucket replaces building, comparing
  and allocating a key for every document.
- Columns are opened once per segment and aggregation. Values are read a block of 1024 documents at a time. A bucket
  sorts the block into its buckets and passes each bucket's documents on to the aggregations nested in it. Each
  state still sees its documents in doc id order, so sums and percentiles round exactly as before.
- With `size: 0`, the search no longer runs the hits collector next to the aggregations: the matches they collect
  give the count. Matches are taken from the query a block at a time.

| search | before ms ([mixed load](2026-12-14-mixed-load.md)) | now ms | speedup | opensearch ms | edgewit vs opensearch |
|---|---:|---:|---:|---:|---:|
| hourly-agg | 179.8 | 23.0 | 7.8× | 2.8 | 8.3× slower |
| hourly-agg-with-filter-and-metrics | 465.2 | 103.7 | 4.5× | 115.7 | **1.1× faster** |
| status-terms-agg | 140.8 | 27.6 | 5.1× | 55.9 | **2.0× faster** |

| clients | edgewit requests/s before | now | opensearch |
|---:|---:|---:|---:|
| 1 | 12.6 | 18.2 | 71.8 |
| 4 | 22.3 | 32.8 | 137.4 |
| 16 | 22.6 | 36.3 | 151.9 |

OpenSearch counts `hourly-agg` (a `date_histogram` over every document) from its points index, one range count per
bucket, without reading a value per document. That counting from the index is the next step for that search. The
other searches did not change in this round. The full tables follow.

## Search latency (ms, one client)

| search | edgewit p50 | edgewit p90 | opensearch p50 | opensearch p90 | edgewit faster than opensearch (p50) | hits.total agree |
|---|---:|---:|---:|---:|---:|---|
| match-all | 2.21 | 3.16 | 1.98 | 2.36 | 0.90× | yes |
| term | 0.93 | 1.48 | 1.78 | 2.21 | 1.91× | yes |
| multi-term-filter | 25.56 | 31.01 | 2.26 | 2.55 | 0.09× | yes |
| range | 10.43 | 13.34 | 2.06 | 2.34 | 0.20× | yes |
| 200s-in-range | 67.61 | 86.87 | 3.73 | 4.30 | 0.06× | yes |
| 400s-in-range | 15.75 | 22.75 | 2.20 | 2.61 | 0.14× | yes |
| hourly-agg | 22.99 | 27.53 | 2.77 | 3.38 | 0.12× | yes |
| hourly-agg-with-filter-and-metrics | 103.72 | 120.71 | 115.70 | 136.45 | 1.12× | yes |
| status-terms-agg | 27.55 | 33.62 | 55.88 | 75.53 | 2.03× | yes |
| desc-sort-size | 34.44 | 47.60 | 2.19 | 3.39 | 0.06× | yes |
| asc-sort-size | 74.50 | 84.30 | 1.67 | 1.93 | 0.02× | yes |
| range-size | 24.79 | 27.83 | 2.09 | 2.61 | 0.08× | yes |
| desc-sort-timestamp | 116.79 | 154.79 | 17.42 | 19.50 | 0.15× | yes |
| asc-sort-timestamp | 29.16 | 38.93 | 10.70 | 14.39 | 0.37× | yes |
| match-request | 81.80 | 99.43 | 2.15 | 2.75 | 0.03× | yes |
| match-request-and | 123.44 | 144.14 | 13.23 | 15.63 | 0.11× | yes |
| match-phrase-request | 138.07 | 150.89 | 33.09 | 37.02 | 0.24× | yes |
| multi-match-request | 22.43 | 26.86 | 2.28 | 6.07 | 0.10× | yes |
| prefix-request | 2.17 | 2.55 | 1.75 | 2.23 | 0.81× | yes |
| wildcard-request-raw | 90.64 | 103.74 | 8.50 | 10.61 | 0.09× | yes |
| match-with-sort | 164.19 | 204.57 | 17.12 | 20.64 | 0.10× | yes |

## Mixed load (every search, round-robin)

| clients | server | requests/s | p50 ms | p99 ms | errors |
|---:|---|---:|---:|---:|---:|
| 1 | edgewit | 18.2 | 28.67 | 180.24 | 0 |
| 1 | opensearch | 71.8 | 2.67 | 116.49 | 0 |
| 4 | edgewit | 32.8 | 79.10 | 386.70 | 0 |
| 4 | opensearch | 137.4 | 2.68 | 282.97 | 0 |
| 16 | edgewit | 36.3 | 231.80 | 1522.73 | 0 |
| 16 | opensearch | 151.9 | 94.33 | 356.02 | 0 |
