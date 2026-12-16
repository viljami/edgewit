# Benchmarks

## Memory (spec §8a)

Memory used against documents inserted with `_bulk`, on the release image. RSS is read from the container's own
cgroup (anonymous plus mapped file memory, without the page cache); disk is `du -sb` of the data directory. Method and
dataset: [ADR 0007](adr/0007-bulk-streaming-and-batches.md). The raw numbers are in
[`bench/memory.csv`](../bench/memory.csv).

To run it (needs Docker and an image, here `edgewit:local`):

```sh
cargo run --release -p edgewit-bench -- run --image edgewit:local --csv bench/memory.csv
cargo run --release -p edgewit-bench -- chart bench/memory.csv
```

`run` replaces only its own architecture's rows, so running it on amd64 and arm64 fills both charts.

These numbers were measured on a 4-core amd64 cloud container with the default `writer_memory_mb` (50). The arm64
chart appears once the benchmark runs on an arm64 machine or in CI. Idle RSS after the last commit, at 1M documents:
335 MiB on amd64. There is no gate yet: targets come in M9.

### amd64

```mermaid
xychart-beta
    title "Edgewit RSS by documents inserted (amd64)"
    x-axis "documents (thousands)" [100, 200, 300, 400, 500, 600, 700, 800, 900, 1000]
    y-axis "RSS (MiB)" 0 --> 350
    line [237, 256, 260, 282, 287, 307, 307, 317, 335, 335]
```

| documents | RSS (MiB) | disk (MiB) |
|---:|---:|---:|
| 100000 | 237 | 8 |
| 200000 | 256 | 18 |
| 300000 | 260 | 18 |
| 400000 | 282 | 26 |
| 500000 | 287 | 34 |
| 600000 | 307 | 32 |
| 700000 | 307 | 41 |
| 800000 | 317 | 50 |
| 900000 | 335 | 48 |
| 1000000 | 335 | 57 |


## Edgewit against OpenSearch

`edgewit-bench compare` loads the same corpus into Edgewit and OpenSearch, one after the other, with the same mapping,
and runs the same searches on each. It measures `_bulk` ingest time, search latency as one client sees it (p50 and
p90 after warm-up), resident memory from each container's cgroup and the data directory's size, and checks that both
servers report the same `hits.total` for every search.

- **Corpus:** OpenSearch Benchmark's [`http_logs`](https://github.com/opensearch-project/opensearch-benchmark-workloads/tree/main/http_logs)
  web server logs. `documents-181998` has 2.7M documents (364 MB); larger files work the same way.
- **Mapping:** `http_logs`' own, cut to the types both servers have: `clientip` is `keyword` instead of `ip`,
  `request.raw` has no `ignore_above`, and `message` and `geoip` are left out (that file has neither).
- **Searches:** `http_logs`' search operations (term, bool filter, ranges, hourly `date_histogram` with and without
  metrics, sorts), a `terms` aggregation in place of `multi_terms`, and full-text searches on `request`
  (`match`, `match_phrase`, `multi_match`, `prefix`, `wildcard`). They are in
  [`workload.rs`](../crates/edgewit-bench/src/workload.rs).
- **Servers:** [`bench/compare/docker-compose.yaml`](../bench/compare/docker-compose.yaml) gives both the same
  limits (2 CPUs and 2 GiB by default; OpenSearch's heap is 1 GiB). Change them with `BENCH_CPUS`,
  `BENCH_MEMORY` and `BENCH_HEAP`.
- **Caches:** OpenSearch's searches carry `request_cache=false`, because one search repeated 50 times would otherwise
  measure its shard request cache. Its node query cache stays on, as in production.
- **Baseline:** [`bench/compare/results/2026-12-13-baseline.md`](../bench/compare/results/2026-12-13-baseline.md),
  the full 2.7M documents before any optimization; later rounds are beside it in [`bench/compare/results`](../bench/compare/results), and the first mixed-load run is
  [`2026-12-14-mixed-load.md`](../bench/compare/results/2026-12-14-mixed-load.md).
  The latest is [`2026-12-15-phrase-wildcard.md`](../bench/compare/results/2026-12-15-phrase-wildcard.md).

To run it (needs Docker, about 3 GB of disk and 10 minutes):

```sh
docker build -t edgewit:local .
docker compose -f bench/compare/docker-compose.yaml up -d
data=$(bench/compare/fetch.sh)          # documents-181998; or: bench/compare/fetch.sh documents-211998
cargo run --release -p edgewit-bench -- compare --data "$data" \
  --edgewit-container compare-edgewit --opensearch-container compare-opensearch --out bench/compare.md
docker compose -f bench/compare/docker-compose.yaml down -v
```

Other flags: `--docs N` loads only the first N documents, `--clients N` sets how many `_bulk` requests are in
flight (4), `--bulk N` the documents per request (5000), `--warmup N` and `--iterations N` the runs per search
(10 and 50), `--skip-ingest true` searches the indices already loaded, and `--edgewit none` or
`--opensearch none` measures one server only. `--load 1,4,16` adds a mixed-load table: for each client count,
that many clients send every search round-robin for `--load-seconds N` (20), and the table gives requests per
second, p50 and p99 latency and errors per server.

## One index against monthly indices

`edgewit-bench layout` loads the same synthetic sensor readings (10 sensors, one reading a minute; `--sensors`,
`--interval-secs` and `--days` change that) into one index and into one index per month. It then times
dashboard searches on both layouts: counts and per-sensor `date_histogram` averages over the last day, week, month and
year, plus the latest reading. On the monthly indices it searches both by pattern (`layout-m-*`) and by naming only
the months the window touches. It fails if the layouts disagree on `hits.total`. This answers #141's question: does
one index with `index.data.retention` search as fast as monthly indices?

```sh
cargo build --release -p edgewit -p edgewit-bench
EDGEWIT_DATA_DIR=/tmp/layout ./target/release/edgewit &
./target/release/edgewit-bench layout --url http://127.0.0.1:9200 --out bench/layout.md
```

First result: [`docs/benchmarks/layout-2026-12-16-one-vs-monthly.md`](benchmarks/layout-2026-12-16-one-vs-monthly.md),
with 5.26 M readings over one year. One index was as fast as monthly indices for every window, and twice as fast for
the latest reading.
