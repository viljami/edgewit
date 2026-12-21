# Edgewit, OpenSearch and Quickwit after "smaller on disk, faster `_bulk`" (three-way)

The comparison run again, once, from empty volumes with ingest included, after ADRs 0082, 0083 and 0084: Edgewit
vNEXT, OpenSearch 3.10.1 and Quickwit 0.9.3, each in Docker with 2 CPUs and 2 GiB on a 4-core amd64 cloud container,
all 2,708,746 http_logs documents (`documents-181998`), 4 `_bulk` clients of 5,000 documents, then the 21 searches and
the mixed load at 1, 4 and 16 clients. Quickwit's partial request cache is off and OpenSearch's request cache is off.

```sh
docker compose -f bench/compare/docker-compose.yaml down -v && docker compose -f bench/compare/docker-compose.yaml up -d
edgewit-bench compare --data documents-181998.json --load 1,4,16 \
  --edgewit-container compare-edgewit --opensearch-container compare-opensearch --quickwit-container compare-quickwit
```

Edgewit against [2026-12-19](2026-12-19-three-way.md), which ran on another machine of the same kind:

| | 2026-12-19 | this run |
|---|---:|---:|
| disk MiB | 252 | 138 |
| `_bulk` docs/s | 52,573 | 96,706 |
| OpenSearch disk MiB | 179 | 186 |
| OpenSearch `_bulk` docs/s | 66,256 | 73,881 |

Edgewit now stores the data in about a quarter less disk than OpenSearch and loads it about 30% faster. Each step on
its own, Edgewit alone on this machine: compact ids and zstd (ADR 0082) 256 → 138 MiB; skipping the lookup and delete
for generated ids (ADR 0083) about 69,000 → 82,000 docs/s; no per-document copies of the index (ADR 0084) about
82,000 → 97,000 docs/s.

## Ingest and resources

| server | docs | ingest s | docs/s | RSS after ingest MiB | RSS after searches MiB | disk MiB |
|---|---:|---:|---:|---:|---:|---:|
| edgewit | 2708746 | 28.0 | 96706 | 260 | 226 | 138 |
| opensearch | 2708746 | 36.7 | 73881 | 1485 | 1513 | 186 |
| quickwit | 2708746 | 399.0 | 6789 | 343 | 396 | 701 |

## Search latency (ms, one client)

| search | edgewit p50 | edgewit p90 | opensearch p50 | opensearch p90 | quickwit p50 | quickwit p90 | edgewit faster than opensearch (p50) | edgewit faster than quickwit (p50) | hits.total agree |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| match-all | 0.39 | 0.42 | 2.17 | 2.70 | 7.52 | 8.47 | 5.59× | 19.35× | yes |
| term | 0.42 | 0.46 | 2.16 | 3.42 | 7.61 | 8.22 | 5.18× | 18.26× | edgewit: 10000 gte, opensearch: 10000 gte, quickwit: 1256 eq |
| multi-term-filter | 1.00 | 1.20 | 2.86 | 3.99 | 7.96 | 8.71 | 2.85× | 7.93× | edgewit: 10000 gte, opensearch: 10000 gte, quickwit: 1182 eq |
| range | 0.79 | 1.17 | 2.93 | 3.29 | 19.48 | 20.88 | 3.72× | 24.79× | yes |
| 200s-in-range | 0.96 | 1.07 | 3.68 | 4.65 | 26.94 | 28.62 | 3.83× | 28.08× | yes |
| 400s-in-range | 0.56 | 0.61 | 3.37 | 4.52 | 9.69 | 10.81 | 6.05× | 17.41× | yes |
| hourly-agg | 1.61 | 1.77 | 3.80 | 5.80 | 24.50 | 26.83 | 2.36× | 15.20× | yes |
| hourly-agg-with-filter-and-metrics | 15.99 | 17.29 | 87.83 | 94.57 | 58.73 | 62.31 | 5.49× | 3.67× | yes |
| status-terms-agg | 11.04 | 12.03 | 34.42 | 36.24 | 14.34 | 15.36 | 3.12× | 1.30× | yes |
| desc-sort-size | 1.72 | 2.42 | 3.08 | 3.34 | 18.77 | 21.71 | 1.79× | 10.92× | yes |
| asc-sort-size | 1.09 | 1.27 | 1.68 | 1.78 | 20.69 | 28.94 | 1.55× | 19.07× | yes |
| range-size | 1.67 | 1.90 | 1.97 | 2.33 | 7.65 | 8.27 | 1.18× | 4.59× | yes |
| desc-sort-timestamp | 1.20 | 1.30 | 13.08 | 14.61 | 6.83 | 7.34 | 10.92× | 5.71× | yes |
| asc-sort-timestamp | 0.96 | 1.18 | 7.54 | 7.88 | 16.86 | 18.61 | 7.86× | 17.56× | yes |
| match-request | 0.90 | 1.02 | 2.04 | 2.21 | 9.25 | 9.87 | 2.27× | 10.30× | yes |
| match-request-and | 11.00 | 11.74 | 11.39 | 12.35 | 18.05 | 23.85 | 1.04× | 1.64× | edgewit: 10000 gte, opensearch: 10000 gte, quickwit: 1969 eq |
| match-phrase-request | 22.61 | 23.28 | 28.43 | 31.34 | 13.32 | 72.76 | 1.26× | 0.59× | yes |
| multi-match-request | 1.55 | 2.01 | 2.57 | 3.37 | 10.61 | 12.35 | 1.66× | 6.85× | yes |
| prefix-request | 0.69 | 0.83 | 1.79 | 2.31 | 12.55 | 13.55 | 2.59× | 18.14× | edgewit: 10000 gte, opensearch: 10000 gte, quickwit: 2898 eq |
| wildcard-request-raw | 4.29 | 4.74 | 7.07 | 13.39 | 26.79 | 28.34 | 1.65× | 6.24× | yes |
| match-with-sort | 1.79 | 1.96 | 12.35 | 13.02 | 12.22 | 21.49 | 6.91× | 6.84× | yes |

## Mixed load (every search, round-robin)

| clients | server | requests/s | p50 ms | p99 ms | errors |
|---:|---|---:|---:|---:|---:|
| 1 | edgewit | 238.1 | 1.58 | 23.44 | 0 |
| 1 | opensearch | 93.7 | 2.59 | 86.32 | 0 |
| 1 | quickwit | 58.1 | 14.78 | 69.90 | 0 |
| 4 | edgewit | 519.2 | 1.86 | 60.79 | 0 |
| 4 | opensearch | 179.7 | 3.26 | 191.28 | 0 |
| 4 | quickwit | 95.5 | 37.13 | 114.10 | 0 |
| 16 | edgewit | 524.8 | 4.77 | 209.34 | 0 |
| 16 | opensearch | 193.3 | 81.04 | 290.68 | 0 |
| 16 | quickwit | 84.5 | 184.95 | 356.68 | 0 |
