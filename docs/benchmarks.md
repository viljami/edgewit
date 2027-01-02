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
335 MiB on amd64. The benchmark has no gate; CI limits memory and search times in a test of its own
([ADR 0174](adr/0174-memory-of-every-aggregation.md)).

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


## Edgewit against OpenSearch, Elasticsearch and Quickwit

`edgewit-bench compare` loads the same corpus into Edgewit, OpenSearch, Quickwit and Elasticsearch, one after the
other, with the same mapping, and runs the same searches on each. It measures `_bulk` ingest time (until every document is
searchable), search latency as one client sees it (p50 and p90 after warm-up), resident memory from each container's
cgroup (idle, after the ingest and after the searches), the data directory's size and how long after its container
starts a server finds the documents again, and checks that the servers report the same `hits.total` for every search.

- **Corpus:** OpenSearch Benchmark's [`http_logs`](https://github.com/opensearch-project/opensearch-benchmark-workloads/tree/main/http_logs)
  web server logs. `documents-181998` has 2.7M documents (364 MB); larger files work the same way.
- **Sensor readings:** `--readings N` loads generated ones in place of the logs, and sends the searches of a dashboard:
  the average, lowest and highest temperature of each sensor over an hour, a day, a week and a month, one sensor alone, the rooms,
  and the latest readings. 20 sensors report every 20 seconds, so 2,592,000 readings are 30 days
  ([`sensors.rs`](../crates/edgewit-bench/src/sensors.rs)).
- **Mapping:** `http_logs`' own for the fields the corpus holds: `clientip` is `ip` (Quickwit's `ip` too) and
  `request.raw` has `ignore_above: 256`; `message` and `geoip` are left out (that file has neither). Before 2.12,
  Edgewit had no `ip` type, so `clientip` was a `keyword`.
- **Searches:** `http_logs`' search operations (term, bool filter, ranges, hourly `date_histogram` with and without
  metrics, sorts), a `terms` aggregation in place of `multi_terms` (which Edgewit has since 2.12, but Quickwit
  has not), and full-text searches on `request`
  (`match`, `match_phrase`, `multi_match`, `prefix`, `wildcard`). They are in
  [`workload.rs`](../crates/edgewit-bench/src/workload.rs). Histograms use `fixed_interval: 1h` and `match` its
  operator as `AND`: Quickwit takes no other spelling, and they mean the same to OpenSearch and Edgewit.
- **Quickwit** runs through its own index API and its Elasticsearch-compatible `_bulk`, `_search` and `_count`
  ([`quickwit.rs`](../crates/edgewit-bench/src/quickwit.rs)). It has no multi-fields, so `request.raw` is a second
  field, `request_raw`, copied from `request` by the client, and searches name it. `request` uses a regex tokenizer
  that splits words as OpenSearch's `standard` tokenizer does (it gave the same tokens on every sampled value), so
  `match` searches find the same documents. Its 429 answers while it opens shards are retried per document. Its
  totals are its own: it ignores `track_total_hits`, and for some searches reports fewer hits than match, with
  relation `eq`.
- **Servers:** [`bench/compare/docker-compose.yaml`](../bench/compare/docker-compose.yaml) gives all four the same
  limits (2 CPUs and 2 GiB by default; the heaps of OpenSearch and Elasticsearch are 1 GiB). Change them with
  `BENCH_CPUS`, `BENCH_MEMORY` and `BENCH_HEAP`; pin the versions with `OPENSEARCH_VERSION`, `ELASTICSEARCH_VERSION` and
  `QUICKWIT_VERSION`.
- **Caches:** the searches of Edgewit, OpenSearch and Elasticsearch carry `request_cache=false`, and Quickwit's partial request cache is off
  ([`quickwit.yaml`](../bench/compare/quickwit.yaml)), because one search repeated 50 times would otherwise measure
  a cache lookup. OpenSearch's node query cache and Quickwit's split caches stay on, as in production.
- **Baseline:** [`bench/compare/results/2026-12-13-baseline.md`](../bench/compare/results/2026-12-13-baseline.md),
  the full 2.7M documents against OpenSearch before any optimization; later rounds are beside it in
  [`bench/compare/results`](../bench/compare/results). Quickwit joined in
  [`2026-12-18-quickwit-baseline.md`](../bench/compare/results/2026-12-18-quickwit-baseline.md), and the search
  work that run led to is ADR 0031. After ADRs 0036 and 0037 came
  [`2026-12-19-three-way.md`](../bench/compare/results/2026-12-19-three-way.md), and after ADRs 0082 to 0084 (compact
  ids, zstd documents and a faster `_bulk`, Edgewit 3.43.0)
  [`2026-12-21-smaller-faster-bulk.md`](../bench/compare/results/2026-12-21-smaller-faster-bulk.md).
  [`three-way-2026-12-28.md`](benchmarks/three-way-2026-12-28.md) found that Edgewit 28.4.0 was slower than 3.43.0, and
  [`three-way-2026-12-29.md`](benchmarks/three-way-2026-12-29.md) measured 29.0.1 after the fix. The latest is
  [`four-way-2027-01-02.md`](benchmarks/four-way-2027-01-02.md), with Edgewit 39.1.0 and, for the first time,
  Elasticsearch. The latest with sensor readings is
  [`sensors-2027-01-02.md`](benchmarks/sensors-2027-01-02.md). The numbers of every round are in
  [`bench/compare/results/2027-01-02`](../bench/compare/results/2027-01-02) as CSV.
- **Rounds:** one run can mislead. On 28 December, OpenSearch loaded a quarter more documents a second in its second round
  than in its first and served over half more requests under load, on the same machine, so the numbers are medians of
  three rounds. Do the same before publishing a comparison.

To run all of it (needs Docker, Rust, and about 8 GB of disk):

```sh
docker build -t edgewit:local .         # or: export EDGEWIT_IMAGE=ghcr.io/viljami/edgewit:latest
bench/compare/run.sh                    # the web server logs
READINGS=2592000 OUT=bench/compare/out-sensors bench/compare/run.sh
```

[`run.sh`](../bench/compare/run.sh) gives each server the machine to itself, in three rounds, and ends with a table of the
medians in `bench/compare/out/medians.md`. Each round's numbers are beside it, as Markdown and as CSV
(`server,measure,value`). `SERVERS="edgewit opensearch" ROUNDS=1 ARGS="--docs 100000"` makes a shorter run. To
measure servers that run already:

```sh
cargo run --release -p edgewit-bench -- compare --data "$(bench/compare/fetch.sh)" --load 1,4,16 \
  --edgewit-container compare-edgewit --opensearch-container compare-opensearch \
  --quickwit-container compare-quickwit --elasticsearch-container compare-elasticsearch --out bench/compare.md
cargo run --release -p edgewit-bench -- medians first.csv second.csv third.csv
```

Other flags: `--docs N` loads only the first N documents, `--clients N` sets how many `_bulk` requests are in
flight (4), `--bulk N` the documents per request (5000), `--warmup N` and `--iterations N` the runs per search
(10 and 50), `--skip-ingest true` searches the indices already loaded, and `--edgewit none`, `--opensearch none`,
`--elasticsearch none` or `--quickwit none` leaves a server out. `--load 1,4,16` adds a mixed-load table: for each client count, that many
clients send every search round-robin for `--load-seconds N` (20), and the table gives requests per second, p50 and
p99 latency and errors per server.

## A cluster, and more data

`compare` also measures clusters, on a corpus of any size (33.2.0). This is the first step towards a published comparison
at 10 TB. No result at that size exists yet.

- **`--grow-to N`** loads `N` documents made from the `--data` file. It repeats the file's requests, statuses and sizes
  in their order, spreads the timestamps evenly over the 88 days of `http_logs`, and gives each pass over the file other
  client addresses, up to 256 times as many. Document `n` is always the same, so two servers get the same corpus. At
  about 134 bytes a document, 7.5 million are 1 GB and 75 billion are 10 TB. The number of different requests stays that
  of the file, so take a larger file (`fetch.sh documents-211998`) for a larger vocabulary. The index comes out a little larger than
  that of the real file: 161 MB against 146 MB for 2.7 million documents, each merged into one segment.
- **`--edgewit URL,URL,URL`** names the nodes of a cluster, and `--opensearch` too. `_bulk` requests go to them in turn,
  client `n` of the load runs asks node `n`, and the searches of one client go to the first.
- **`--shards N`** and **`--replicas N`** lay the index out. With replicas, the ingest starts and ends when every copy is
  in sync. The time of the last wait counts.
- **Disk** is what `_stats` counts for all copies when no container is named. Memory is then left out: read it on each
  node, for example with `docker stats`.

[`bench/cluster`](../bench/cluster) has the machines on AWS: `main.tf` makes the data nodes, with local NVMe disks, and
one machine to send the load, in one placement group. `start.sh` starts a fresh cluster of either engine on them and
deletes the one that ran before. Security is off, so only your own address reaches SSH and nothing else is open. The
machines cost money until `terraform destroy`.

```sh
cd bench/cluster
terraform init
terraform apply -var key_name=my-key -var operator_cidr=203.0.113.7/32   # -var nodes=6 -var node_type=i8g.4xlarge
export HOSTS=$(terraform output -raw hosts) NODES=$(terraform output -raw nodes)
./start.sh edgewit                       # later: ./start.sh opensearch
# On the loader, in a clone of this repository, with the NODES of above:
servers=$(echo "$NODES" | sed 's/[^,]*/http:\/\/&:9200/g')
cargo run --release -p edgewit-bench -- compare --data "$(bench/compare/fetch.sh)" --grow-to 750000000 \
  --shards 12 --replicas 1 --clients 32 --load 1,16,64 --edgewit "$servers" --opensearch none --quickwit none
terraform destroy -var key_name=my-key -var operator_cidr=203.0.113.7/32
```

## Nested buckets

`cargo bench -p edgewit-core --bench buckets` times bucket aggregations inside each other on one million documents with
two keyword fields of 1,000 values each, about 630,000 pairs of values. Best of five searches in one process, on a
4-core cloud container, before and after [ADR 0123](adr/0123-faster-nested-buckets.md):

| Search | Before | After |
|---|---:|---:|
| `terms` in `terms` | 4.2 s | 0.8 s |
| the same with a `sum` | 4.2 s | 1.2 s |
| `composite`, first page | 6.5 s | 0.7 s |
| the same with a `sum` | 9.4 s | 1.1 s |
| `multi_terms` | 7.8 s | 1.0 s |

### Fields with more than 65,536 values

A `terms` aggregation on such a `keyword` field looked up the text of every document's value until 5.2.0; now it looks
up each value once per segment ([ADR 0123](adr/0123-faster-nested-buckets.md)). One million documents, a field `a`
with 100,000 values and a field `b` with 99,991, one search each:

| Search | Before | After |
|---|---:|---:|
| `terms` on `a` | 8.2 s | 1.3 s |
| the same ordered by a `sum` | 10.2 s | 1.5 s |
| `terms` on `b` in `terms` on `a` | 14.7 s | 6.4 s |
| `terms` on a field with a different value in every document | 11.6 s | 8.8 s |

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
