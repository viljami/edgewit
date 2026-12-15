# Phrase and wildcard

Same setup as the [baseline](2026-12-13-baseline.md): 2,708,746 http_logs documents, Docker with 2 CPUs and 2 GiB per
server, OpenSearch 3.10.1 with `request_cache=false`, run with `--skip-ingest true --load 1,4,16`. This is the second
of two runs, both servers warm. The changes target the two searches that cost Edgewit most of its CPU in the
[previous run](2026-12-15-shared-count.md):

- An exact phrase that only wants the best hits bounds each candidate document's score by its least frequent term
  there and the document's length, as Lucene's `ExactPhraseMatcher` does, and reads positions only where that bound
  can still win. Position buffers are reused instead of allocated for every document.
- Wildcard and prefix patterns match terms without allocating, with byte fast paths for `literal`, `*literal` and
  `*literal*`. A pattern that covers more than a sixteenth of a segment's documents on a keyword field reads the
  matching term ordinals from the keyword column instead of merging every term's postings.

Edgewit now serves more requests per second than OpenSearch at every load:

| clients | edgewit requests/s | opensearch requests/s | edgewit p50 ms | opensearch p50 ms |
|---:|---:|---:|---:|---:|
| 1 | 117.1 | 77.7 | 2.74 | 2.55 |
| 4 | 242.3 | 151.0 | 4.48 | 2.91 |
| 16 | 249.2 | 159.6 | 9.91 | 90.47 |

OpenSearch ran slower on this machine than in the previous run (159.6 against 210.4 requests/s at 16 clients, same
build), so compare the two servers within this run. Edgewit's 249.2 also beats OpenSearch's best earlier figure.
Edgewit went from 151.8 to 249.2 requests/s at 16 clients. Its p99 at 16 clients is higher than OpenSearch's (492 ms
against 385): the slowest searches, the filtered hourly aggregation and the wildcard, wait behind each other.

The wildcard search is still slower than OpenSearch's (18.6 ms against 6.7). The phrase search is now faster
(23.4 ms against 30.0). The remaining ideas, such as a reversed or n-gram index for leading wildcards, are in
"Edgewit: faster phrase and wildcard searches". The full tables follow.

## Ingest and resources

| server | docs | ingest s | docs/s | RSS after ingest MiB | RSS after searches MiB | disk MiB |
|---|---:|---:|---:|---:|---:|---:|
| edgewit | 2708746 | 0.0 | – | 263 | 274 | 253 |
| opensearch | 2708746 | 0.0 | – | 1526 | 1534 | 177 |

## Search latency (ms, one client)

| search | edgewit p50 | edgewit p90 | opensearch p50 | opensearch p90 | edgewit faster than opensearch (p50) | hits.total agree |
|---|---:|---:|---:|---:|---:|---|
| match-all | 0.52 | 0.68 | 1.52 | 1.96 | 2.94× | yes |
| term | 0.61 | 0.76 | 1.47 | 1.74 | 2.42× | yes |
| multi-term-filter | 2.27 | 3.00 | 1.53 | 1.70 | 0.67× | yes |
| range | 1.21 | 1.52 | 1.56 | 1.83 | 1.29× | yes |
| 200s-in-range | 2.40 | 2.62 | 2.86 | 3.07 | 1.19× | yes |
| 400s-in-range | 4.49 | 5.27 | 1.53 | 1.73 | 0.34× | yes |
| hourly-agg | 3.83 | 6.41 | 1.93 | 2.25 | 0.50× | yes |
| hourly-agg-with-filter-and-metrics | 43.57 | 46.75 | 123.89 | 153.83 | 2.84× | yes |
| status-terms-agg | 20.30 | 23.02 | 49.04 | 54.81 | 2.42× | yes |
| desc-sort-size | 3.50 | 3.68 | 1.56 | 1.80 | 0.45× | yes |
| asc-sort-size | 1.13 | 1.23 | 1.38 | 1.68 | 1.23× | yes |
| range-size | 1.80 | 1.93 | 1.65 | 1.86 | 0.92× | yes |
| desc-sort-timestamp | 1.67 | 1.98 | 20.54 | 21.75 | 12.32× | yes |
| asc-sort-timestamp | 1.11 | 1.24 | 10.38 | 12.25 | 9.36× | yes |
| match-request | 1.79 | 1.95 | 1.33 | 1.55 | 0.74× | yes |
| match-request-and | 16.59 | 17.89 | 11.66 | 14.63 | 0.70× | yes |
| match-phrase-request | 23.37 | 29.57 | 29.95 | 37.04 | 1.28× | yes |
| multi-match-request | 5.29 | 8.27 | 1.83 | 2.17 | 0.35× | yes |
| prefix-request | 0.92 | 1.14 | 1.45 | 1.79 | 1.57× | yes |
| wildcard-request-raw | 18.55 | 20.30 | 6.65 | 11.33 | 0.36× | yes |
| match-with-sort | 2.20 | 3.22 | 13.89 | 17.04 | 6.31× | yes |

## Mixed load (every search, round-robin)

| clients | server | requests/s | p50 ms | p99 ms | errors |
|---:|---|---:|---:|---:|---:|
| 1 | edgewit | 117.1 | 2.74 | 51.42 | 0 |
| 1 | opensearch | 77.7 | 2.55 | 127.23 | 0 |
| 4 | edgewit | 242.3 | 4.48 | 100.87 | 0 |
| 4 | opensearch | 151.0 | 2.91 | 265.08 | 0 |
| 16 | edgewit | 249.2 | 9.91 | 492.12 | 0 |
| 16 | opensearch | 159.6 | 90.47 | 384.50 | 0 |
