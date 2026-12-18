# Quickwit joins the comparison (M15 baseline)

The first run with all three servers: Edgewit 2.8.0 (the server code of 2.8.1, which only adds the sidecar outside the image), OpenSearch 3.10.1 and Quickwit 0.9.3, each in Docker with
2 CPUs and 2 GiB on a 4-core amd64 cloud container, loading all 2,708,746 http_logs documents (`documents-181998`)
with the same 4 `_bulk` clients of 5,000 documents, then running the same 21 searches and the mixed load.

What Quickwit needed to run the same workload (all in `edgewit-bench`, see `docs/benchmarks.md`):

- Its own index API and doc mapping. Quickwit has no multi-fields, so `request.raw` is a second field,
  `request_raw`, filled from `request` on the client side, and searches name it.
- A regex tokenizer for `request` that splits words as OpenSearch's `standard` tokenizer does. With Quickwit's
  `default` tokenizer, `match` and `match_phrase` found other documents (`english images gif` with AND matched
  59,695 documents instead of 2,742 on the first 200,000).
- `fixed_interval: 1h` and `operator: AND` in every server's searches: the only spellings Quickwit takes, and the
  same searches for OpenSearch and Edgewit.
- Its partial request cache off (`bench/compare/quickwit.yaml`). With it on, Quickwit answered a repeated
  aggregation from memory in 4.8 ms instead of 60 ms; OpenSearch's request cache is off for the same reason.

Quickwit always counts hits itself and ignores `track_total_hits`. For several searches it reports a total below
the true count with relation `eq` (6,597 for `term`, where the true count is over 10,000): its leaf searches stop
counting early, so its totals are an estimate. The `hits.total agree` column treats OpenSearch's `10000 gte` as
agreeing with any count of at least 10,000.

## Ingest

Separate runs, each from an empty index until every document is searchable:

| server | ingest s | docs/s | disk MiB |
|---|---:|---:|---:|
| edgewit | 55.4 | 48,895 | 252 |
| opensearch | 44.3 | 61,145 | 177 |
| quickwit | 456.2 | 5,937 | 687 |

Quickwit accepts documents into its write-ahead log quickly but answers 429 (rate limited, per document or per
request) while it opens more shards, and indexes them into searchable splits at about 6,000 documents a second
on 2 CPUs. Its disk figure includes that log.

## Searches and load

The searches below ran with `--skip-ingest true` on the loaded indices, after the ingest runs. Quickwit had just
restarted with the cache setting, so its "after ingest" RSS is a fresh process.

## Ingest and resources

| server | docs | ingest s | docs/s | RSS after ingest MiB | RSS after searches MiB | disk MiB |
|---|---:|---:|---:|---:|---:|---:|
| edgewit | 2708746 | 0.0 | – | 285 | 386 | 252 |
| opensearch | 2708746 | 0.0 | – | 1550 | 1550 | 177 |
| quickwit | 2708746 | 0.0 | – | 55 | 149 | 687 |

## Search latency (ms, one client)

| search | edgewit p50 | edgewit p90 | opensearch p50 | opensearch p90 | quickwit p50 | quickwit p90 | edgewit faster than opensearch (p50) | edgewit faster than quickwit (p50) | hits.total agree |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| match-all | 0.57 | 0.73 | 1.19 | 1.32 | 9.86 | 10.54 | 2.10× | 17.44× | yes |
| term | 0.55 | 0.76 | 0.95 | 1.09 | 11.15 | 12.06 | 1.73× | 20.24× | edgewit: 10000 gte, opensearch: 10000 gte, quickwit: 6597 eq |
| multi-term-filter | 1.89 | 2.52 | 1.52 | 1.65 | 10.57 | 12.33 | 0.80× | 5.58× | edgewit: 10000 gte, opensearch: 10000 gte, quickwit: 5917 eq |
| range | 0.75 | 0.89 | 1.38 | 1.52 | 12.04 | 13.69 | 1.84× | 15.99× | yes |
| 200s-in-range | 1.47 | 1.99 | 2.41 | 2.59 | 13.96 | 16.69 | 1.64× | 9.52× | yes |
| 400s-in-range | 4.16 | 6.50 | 1.38 | 1.51 | 11.83 | 12.72 | 0.33× | 2.85× | yes |
| hourly-agg | 4.16 | 5.92 | 2.09 | 2.27 | 24.18 | 30.38 | 0.50× | 5.81× | yes |
| hourly-agg-with-filter-and-metrics | 54.91 | 64.43 | 130.91 | 142.18 | 60.08 | 74.43 | 2.38× | 1.09× | yes |
| status-terms-agg | 22.16 | 29.13 | 54.25 | 57.58 | 19.01 | 21.23 | 2.45× | 0.86× | yes |
| desc-sort-size | 3.73 | 3.95 | 1.76 | 1.98 | 18.39 | 21.33 | 0.47× | 4.93× | yes |
| asc-sort-size | 1.06 | 1.41 | 1.22 | 1.54 | 19.95 | 25.05 | 1.16× | 18.87× | yes |
| range-size | 1.83 | 2.30 | 1.64 | 1.79 | 11.78 | 12.67 | 0.90× | 6.44× | yes |
| desc-sort-timestamp | 1.41 | 1.76 | 8.63 | 10.38 | 9.51 | 11.25 | 6.13× | 6.75× | yes |
| asc-sort-timestamp | 1.21 | 1.49 | 10.22 | 11.57 | 15.13 | 17.15 | 8.46× | 12.52× | yes |
| match-request | 2.08 | 2.69 | 0.84 | 1.02 | 12.10 | 14.10 | 0.40× | 5.81× | yes |
| match-request-and | 16.17 | 20.35 | 12.95 | 13.91 | 16.32 | 19.43 | 0.80× | 1.01× | yes |
| match-phrase-request | 24.92 | 31.54 | 26.86 | 29.82 | 32.81 | 38.39 | 1.08× | 1.32× | yes |
| multi-match-request | 5.02 | 8.05 | 0.97 | 1.12 | 14.19 | 15.55 | 0.19× | 2.83× | yes |
| prefix-request | 1.05 | 1.18 | 0.86 | 1.00 | 19.40 | 20.67 | 0.82× | 18.48× | yes |
| wildcard-request-raw | 17.51 | 18.64 | 7.28 | 8.77 | 27.56 | 34.23 | 0.42× | 1.57× | yes |
| match-with-sort | 1.94 | 2.57 | 9.62 | 10.01 | 15.40 | 19.84 | 4.96× | 7.94× | yes |

## Mixed load (every search, round-robin)

| clients | server | requests/s | p50 ms | p99 ms | errors |
|---:|---|---:|---:|---:|---:|
| 1 | edgewit | 126.8 | 2.30 | 54.66 | 0 |
| 1 | opensearch | 91.3 | 1.82 | 123.52 | 0 |
| 1 | quickwit | 54.5 | 14.79 | 67.50 | 0 |
| 4 | edgewit | 246.3 | 4.09 | 104.12 | 0 |
| 4 | opensearch | 173.1 | 2.14 | 253.54 | 0 |
| 4 | quickwit | 81.2 | 44.44 | 128.05 | 0 |
| 16 | edgewit | 247.5 | 8.89 | 501.16 | 0 |
| 16 | opensearch | 170.3 | 86.25 | 366.92 | 0 |
| 16 | quickwit | 75.0 | 208.89 | 347.29 | 0 |
