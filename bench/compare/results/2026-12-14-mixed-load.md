# Mixed load: throughput with several clients

Same setup as the [baseline](2026-12-13-baseline.md): 2,708,746 http_logs documents, Docker with 2 CPUs and 2 GiB per
server, OpenSearch 3.10.1 with `request_cache=false`. Edgewit at baaeec1 (2.0.0-alpha.38), the code of
[round 3](2026-12-13-value-ranges.md). Run with `--skip-ingest true --load 1,4,16` right after both containers
restarted, so the one-client table starts from a colder page cache than round 3's.

The new table has 1, 4 and 16 clients each sending all 21 searches in turn for 20 seconds.

- With one client, OpenSearch serves 5.6 times as many requests per second (70 against 12.6).
- Edgewit gains from a second client (22 requests/s at 4 clients) and then stops: both containers have 2 CPUs, and
  Edgewit already uses them both. Its throughput is bound by CPU per request, not by locking or queueing.
- OpenSearch reaches 139 requests/s at 16 clients, 6.2 times Edgewit's, and its p99 stays under half a second
  where Edgewit's reaches 4.3 s.

So the work in the plan (cheaper aggregations, lazy scorers, block-max WAND) is also what raises throughput: there is
no separate concurrency bottleneck to fix first.

## Search latency (ms, one client)

| search | edgewit p50 | edgewit p90 | opensearch p50 | opensearch p90 | edgewit faster than opensearch (p50) | hits.total agree |
|---|---:|---:|---:|---:|---:|---|
| match-all | 2.21 | 3.04 | 4.41 | 5.29 | 1.99× | yes |
| term | 0.90 | 1.16 | 4.61 | 5.62 | 5.13× | yes |
| multi-term-filter | 22.60 | 25.39 | 5.33 | 6.37 | 0.24× | yes |
| range | 9.70 | 12.36 | 4.25 | 5.65 | 0.44× | yes |
| 200s-in-range | 65.34 | 75.55 | 5.72 | 8.01 | 0.09× | yes |
| 400s-in-range | 15.80 | 21.96 | 3.83 | 4.94 | 0.24× | yes |
| hourly-agg | 179.75 | 232.66 | 4.68 | 6.28 | 0.03× | yes |
| hourly-agg-with-filter-and-metrics | 465.15 | 487.12 | 110.64 | 120.91 | 0.24× | yes |
| status-terms-agg | 140.77 | 148.38 | 43.13 | 46.26 | 0.31× | yes |
| desc-sort-size | 29.19 | 31.75 | 3.75 | 5.43 | 0.13× | yes |
| asc-sort-size | 68.11 | 74.64 | 2.99 | 4.53 | 0.04× | yes |
| range-size | 24.18 | 26.31 | 3.20 | 3.72 | 0.13× | yes |
| desc-sort-timestamp | 114.25 | 124.68 | 20.64 | 25.74 | 0.18× | yes |
| asc-sort-timestamp | 25.56 | 29.93 | 13.15 | 17.90 | 0.51× | yes |
| match-request | 84.13 | 104.55 | 3.33 | 4.26 | 0.04× | yes |
| match-request-and | 119.79 | 130.66 | 13.10 | 16.09 | 0.11× | yes |
| match-phrase-request | 135.19 | 146.72 | 36.93 | 50.56 | 0.27× | yes |
| multi-match-request | 22.97 | 30.33 | 3.72 | 4.45 | 0.16× | yes |
| prefix-request | 2.40 | 2.95 | 3.32 | 5.13 | 1.38× | yes |
| wildcard-request-raw | 87.36 | 92.19 | 10.02 | 12.03 | 0.11× | yes |
| match-with-sort | 139.71 | 149.22 | 17.16 | 20.61 | 0.12× | yes |

## Mixed load (every search, round-robin)

| clients | server | requests/s | p50 ms | p99 ms | errors |
|---:|---|---:|---:|---:|---:|
| 1 | edgewit | 12.6 | 60.28 | 451.66 | 0 |
| 1 | opensearch | 70.3 | 3.48 | 118.48 | 0 |
| 4 | edgewit | 22.3 | 113.15 | 1090.07 | 0 |
| 4 | opensearch | 124.2 | 4.23 | 298.91 | 0 |
| 16 | edgewit | 22.6 | 472.70 | 4324.82 | 0 |
| 16 | opensearch | 139.4 | 96.64 | 433.40 | 0 |
