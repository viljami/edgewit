# Edgewit, OpenSearch and Quickwit after the search work (M15)

The same comparison as the [baseline](2026-12-18-quickwit-baseline.md), run once from empty volumes with ingest
included: Edgewit with the changes of ADR 0031 (released as 2.8.3), OpenSearch 3.10.1 and Quickwit 0.9.3, each in Docker with
2 CPUs and 2 GiB on a 4-core amd64 cloud container, all 2,708,746 http_logs documents (`documents-181998`), 4 `_bulk`
clients of 5,000 documents, then the 21 searches and the mixed load at 1, 4 and 16 clients. Quickwit's partial
request cache is off and OpenSearch's request cache is off.

```sh
docker compose -f bench/compare/docker-compose.yaml down -v && docker compose -f bench/compare/docker-compose.yaml up -d
edgewit-bench compare --data documents-181998.json --load 1,4,16 \
  --edgewit-container compare-edgewit --opensearch-container compare-opensearch --quickwit-container compare-quickwit
```

What changed in Edgewit since the baseline (ADR 0031): a number `term` reads postings instead of scanning the
column, `dis_max` prunes through its only matching clause, keyword patterns stream the column's own dictionary, and
aggregations collect as the query matches, skip reading values where the column's spans fix the bucket, and count
`terms` per slot. Against the baseline run, at 1 client:

| search | edgewit before ms | edgewit after ms |
|---|---:|---:|
| 400s-in-range | 4.16 | 0.77 |
| multi-match-request | 5.02 | 2.78 |
| wildcard-request-raw | 17.51 | 4.26 |
| multi-term-filter | 1.89 | 1.62 |
| hourly-agg-with-filter-and-metrics | 54.91 | 24.31 |
| status-terms-agg | 22.16 | 18.49 |

and under load, 126.8 → 181.6 requests/s at 1 client, 246.3 → 361.7 at 4 and 247.5 → 385.2 at 16.

This run loaded every server from an empty volume just before searching, so OpenSearch searched freshly written,
partly merged segments; several of its times differ from the baseline run's (`match-with-sort` 2.01 ms here, 9.62 ms
there). Compare the servers within one run.

Quickwit's totals are its own: it ignores `track_total_hits`, and where its leaf searches stop counting early it
reports fewer hits than match, with relation `eq` (`term`: 1,097).

## Ingest and resources

| server | docs | ingest s | docs/s | RSS after ingest MiB | RSS after searches MiB | disk MiB |
|---|---:|---:|---:|---:|---:|---:|
| edgewit | 2708746 | 55.3 | 48949 | 267 | 179 | 252 |
| opensearch | 2708746 | 42.1 | 64367 | 1429 | 1473 | 177 |
| quickwit | 2708746 | 432.8 | 6258 | 310 | 361 | 692 |

## Search latency (ms, one client)

| search | edgewit p50 | edgewit p90 | opensearch p50 | opensearch p90 | quickwit p50 | quickwit p90 | edgewit faster than opensearch (p50) | edgewit faster than quickwit (p50) | hits.total agree |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| match-all | 0.71 | 0.81 | 3.16 | 3.90 | 7.48 | 8.87 | 4.47× | 10.59× | yes |
| term | 0.74 | 0.87 | 3.08 | 3.47 | 8.33 | 8.78 | 4.16× | 11.26× | edgewit: 10000 gte, opensearch: 10000 gte, quickwit: 1097 eq |
| multi-term-filter | 1.62 | 1.84 | 3.32 | 4.34 | 8.68 | 10.60 | 2.05× | 5.36× | yes |
| range | 1.15 | 1.39 | 3.25 | 3.89 | 10.24 | 17.48 | 2.83× | 8.93× | yes |
| 200s-in-range | 1.69 | 1.81 | 5.81 | 8.10 | 11.19 | 25.46 | 3.43× | 6.60× | yes |
| 400s-in-range | 0.77 | 0.94 | 3.69 | 4.58 | 12.31 | 13.35 | 4.76× | 15.90× | yes |
| hourly-agg | 3.74 | 4.00 | 5.26 | 6.48 | 23.54 | 27.11 | 1.41× | 6.30× | yes |
| hourly-agg-with-filter-and-metrics | 24.31 | 26.66 | 123.63 | 149.65 | 58.29 | 85.24 | 5.09× | 2.40× | yes |
| status-terms-agg | 18.49 | 24.70 | 46.46 | 56.85 | 14.49 | 20.76 | 2.51× | 0.78× | yes |
| desc-sort-size | 2.67 | 3.77 | 4.44 | 5.48 | 19.66 | 22.16 | 1.67× | 7.37× | yes |
| asc-sort-size | 1.00 | 1.37 | 2.80 | 3.44 | 18.93 | 20.49 | 2.79× | 18.88× | yes |
| range-size | 1.86 | 2.13 | 3.37 | 3.79 | 10.34 | 11.51 | 1.81× | 5.56× | yes |
| desc-sort-timestamp | 1.40 | 1.83 | 3.87 | 4.72 | 23.87 | 31.13 | 2.76× | 17.03× | yes |
| asc-sort-timestamp | 1.17 | 1.47 | 5.08 | 5.79 | 22.65 | 24.64 | 4.34× | 19.32× | yes |
| match-request | 2.71 | 3.01 | 3.65 | 4.15 | 14.69 | 15.36 | 1.35× | 5.42× | yes |
| match-request-and | 16.45 | 19.89 | 16.54 | 17.52 | 17.43 | 26.06 | 1.01× | 1.06× | edgewit: 10000 gte, opensearch: 10000 gte, quickwit: 1696 eq |
| match-phrase-request | 22.77 | 34.06 | 27.47 | 41.73 | 11.54 | 12.75 | 1.21× | 0.51× | yes |
| multi-match-request | 2.78 | 3.22 | 2.15 | 2.92 | 10.28 | 12.56 | 0.78× | 3.70× | edgewit: 10000 gte, opensearch: 10000 gte, quickwit: 8750 eq |
| prefix-request | 1.22 | 1.35 | 2.34 | 2.93 | 12.89 | 18.06 | 1.91× | 10.54× | edgewit: 10000 gte, opensearch: 10000 gte, quickwit: 2526 eq |
| wildcard-request-raw | 4.26 | 4.74 | 9.67 | 15.63 | 38.93 | 43.82 | 2.27× | 9.15× | yes |
| match-with-sort | 2.68 | 2.81 | 2.01 | 2.26 | 27.69 | 30.23 | 0.75× | 10.33× | yes |

## Mixed load (every search, round-robin)

| clients | server | requests/s | p50 ms | p99 ms | errors |
|---:|---|---:|---:|---:|---:|
| 1 | edgewit | 181.6 | 1.82 | 33.62 | 0 |
| 1 | opensearch | 104.8 | 2.19 | 87.29 | 0 |
| 1 | quickwit | 54.2 | 15.22 | 81.13 | 0 |
| 4 | edgewit | 361.7 | 2.78 | 72.13 | 0 |
| 4 | opensearch | 168.7 | 2.65 | 279.74 | 0 |
| 4 | quickwit | 84.6 | 41.92 | 143.87 | 0 |
| 16 | edgewit | 385.2 | 6.14 | 292.66 | 0 |
| 16 | opensearch | 196.9 | 76.28 | 332.09 | 0 |
| 16 | quickwit | 68.8 | 221.65 | 420.81 | 0 |
