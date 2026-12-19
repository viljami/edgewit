# Common terms, skipped blocks and numeric sorts (2.12)

Edgewit 2.11.0 against the changes of ADR 0036, and OpenSearch 3.10.1 beside both, on one 4-core amd64 cloud
container: Edgewit pinned to 2 cores (`taskset -c 0,1`), OpenSearch in Docker with 2 CPUs, 2 GiB and a 1 GiB heap
(`request_cache=false`). Both loaded all 2,708,746 http_logs documents (`documents-181998`) with 4 `_bulk` clients
and were searched without a force merge (Edgewit: 6 segments). p50 of the workload's repetitions, one client. The
mapping is 2.11's (`clientip` as `keyword`); 2.12 maps it as `ip`.

```sh
edgewit-bench compare --data documents-181998.json --edgewit http://localhost:9210 \
  --opensearch http://localhost:9211 --quickwit none
```

The OpenSearch column of each pair was measured in the same run as the Edgewit column beside it. OpenSearch's second
run came later, with its JVM warmer.

| search | 2.11 ms | opensearch ms | 2.12 ms | opensearch ms |
|---|---:|---:|---:|---:|
| match-all | 0.74 | 1.83 | 0.44 | 1.45 |
| term | 0.66 | 1.86 | 0.45 | 1.45 |
| multi-term-filter | 1.32 | 2.37 | 1.22 | 2.04 |
| range | 1.10 | 2.15 | 0.71 | 1.67 |
| 200s-in-range | 1.61 | 3.32 | 1.11 | 2.73 |
| 400s-in-range | 0.86 | 2.38 | 0.66 | 1.71 |
| hourly-agg | 3.22 | 3.79 | 3.12 | 2.28 |
| hourly-agg-with-filter-and-metrics | 20.56 | 84.68 | 19.28 | 66.66 |
| status-terms-agg | 20.60 | 32.47 | 19.55 | 22.98 |
| desc-sort-size | 2.67 | 2.28 | 1.67 | 1.92 |
| asc-sort-size | 1.52 | 2.01 | 1.04 | 1.48 |
| range-size | 2.36 | 2.22 | 1.85 | 1.83 |
| desc-sort-timestamp | 1.61 | 18.37 | 1.38 | 16.31 |
| asc-sort-timestamp | 1.42 | 4.77 | 0.98 | 4.41 |
| match-request | 3.41 | 2.01 | 0.99 | 1.69 |
| match-request-and | 24.63 | 14.39 | 12.78 | 11.96 |
| match-phrase-request | 28.86 | 33.47 | 25.95 | 31.12 |
| multi-match-request | 1.81 | 2.78 | 1.68 | 1.94 |
| prefix-request | 0.88 | 2.27 | 0.82 | 1.65 |
| wildcard-request-raw | 4.30 | 8.83 | 4.04 | 6.63 |
| match-with-sort | 2.66 | 16.98 | 1.77 | 15.38 |

`match-request` (3.4 → 1.0 ms), `match-request-and` (24.6 → 12.8 ms) and `desc-sort-size` (2.7 → 1.7 ms) are the
changes' own; the other small gains are run-to-run noise and a warmer page cache. `multi_match` and match-with-sort,
slower than OpenSearch in the M15 run, are faster in both runs here. Still behind: `hourly-agg`, and
`match-request-and` and `range-size` are even.
