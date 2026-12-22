# Edgewit architecture

Owned by the lead dev. Describes how the code is laid out and why; decisions are recorded in `docs/adr/`.
What we build is in `docs/spec.md`.

## Crates

| Crate | Role |
|---|---|
| `edgewit-core` | Library: indices, durable writes, search, aggregations. No HTTP. |
| `edgewit` | Library + binary. The library exposes `app()`, the axum router, and `serve()`, the hyper-util accept loop; the binary loads config, starts logging and calls `serve(listener, app())`. |
| `edgewit-cluster` | The cluster's replicated state (ADR 0022): `ClusterState` and its commands, allocation, the Raft log store, state machine and network (openraft), and the transport's HTTP client. No API handlers. |
| `edgewit-crypto` | The one rustls crypto provider (ring, ADR 0025): assembled from parts rustls does not deprecate and passed to every `builder_with_provider`. |
| `edgewit-sidecar` | **Example, not a workspace member** (ADR 0030): binary `edgewit-sidecar` streams NATS JetStream (`nats`) or Apache Iggy (`iggy`) into `_bulk`, acknowledging each message after Edgewit did. Not built by CI, not in the image. |
| `edgewit-security` | Users, roles, role mappings and action groups as OpenSearch's security plugin has them (ADR 0032): the YAML files, privileges, passwords, which permission each endpoint needs, and the security REST API's resources. No HTTP. |
| `edgewit-e2e` | Tests only, against a running container (`EDGEWIT_URL`) or real OpenSearch (oracle). |
| `edgewit-bench` | The memory and comparison benchmarks (`docs/benchmarks.md`). Never shipped. |
| `edgewit-testkit-snapshot` | Test-only helper for the compat tests' snapshots. Never shipped. |

## `crates/edgewit` foundation modules (M1)

One module per file, 500 lines or fewer; unit tests in `src/<module>/tests.rs`.

| Module | Responsibility | Introduced by |
|---|---|---|
| `lib.rs` | `pub fn app() -> axum::Router`: every route plus the fallbacks | T-002 |
| `main.rs` | Startup: `--version`, config, logging, bind, `serve` | T-002, then T-005/T-006 |
| `serve` | Accept loop: hyper-util auto builder (HTTP/1.1 + h2c) with `TokioTimer`, so hyper's header-read timeout runs; `serve_tls` adds a rustls handshake first | T-002, ADR 0021 |
| `tls` | The rustls acceptor from `tls.cert_file` and `tls.key_file` (ALPN `h2`, `http/1.1`) | ADR 0021 |
| `info` | `GET`/`HEAD /`; `OPENSEARCH_VERSION` and build metadata | T-002 |
| `render` | JSON responses, `?pretty` | T-002 |
| `error` | `OpenSearchError` (spec §5 error shape), unknown-route and 405 fallbacks | T-003 |
| `params` | Per-route query parameter allow lists, `unrecognized parameter` errors | T-004 |
| `health` | `GET /_cluster/health` | T-004 |
| `config` (+ `config/env`) | `Config`, `load(args, env)`: file, env, defaults, fail-fast validation | T-005 |
| `logging` | tracing subscriber from `log.level` | T-006 |
| `openapi` | utoipa document, `/_edgewit/openapi.json`, `/_edgewit/docs` | T-007 |

## Index lifecycle (M2, ADR 0005)

`edgewit-core` modules (one per file, unit tests in sibling `tests.rs`):

| Module | Responsibility | Introduced by |
|---|---|---|
| `catalog` | `Catalog`: open `data_dir`, durable create/delete/mapping update via atomic `catalog.json` replace, `resolve` | T-40 split |
| `error` | `IndexError { kind, reason, index, … }`: OpenSearch's error type plus the fields its body carries | T-40 split, T-89 |
| `create_body` | `PUT /{index}` body: top-level keys, `aliases`; delegates to `settings` and `mapping` | T-53 |
| `settings` | The create body's `settings` | T-40 split |
| `render` | An index as `GET /{index}` shows it | T-50 |
| `mapping` (+ `mapping/merge`, `mapping/dynamic`) | `Mappings` model, parsing, rendering; `merge` adds fields for `PUT _mapping`; `dynamic` infers the fields a document adds under `dynamic: true` (ADR 0026) | T-53–T-56, T-60, T-171 |
| `name` | Index name rules | T-40 split |

`crates/edgewit` adds `indices` (`/{index}`), `mappings` (`/{index}/_mapping`) and `cat` (`/_cat/indices`). `health`
counts one active primary per shard and one unassigned copy per replica (ADR 0019).

## Documents (M3, ADR 0006)

`edgewit-core` modules:

| Module | Responsibility |
|---|---|
| `engine` | `Engine`: the catalog plus one `Shard` per index shard, shard 0 in `<data_dir>/indices/<uuid>/` and shard `n` in `<uuid>/shards/<n>/` (ADR 0019); recovery gate, refresh scheduler tick, commit on shutdown |
| `routing` | The shard OpenSearch routes an `_id` to (murmur3 of the UTF-16 id, `routing_num_shards`) |
| `shard` | One shard's documents: writes serialized under one lock, `_version`/`_seq_no`, live map for real-time GET, tombstones, refresh = commit; writes with a generated id skip the lookup and the delete (`Write`, ADR 0083) |
| `store` | The tantivy index: fixed schema (`_id`, `_source`, `_version`, `_seq_no`), commit payload with the next `_seq_no`; new indices store documents with zstd in 16 KiB blocks (ADR 0082) |
| `wal` | Write-ahead log segments: CRC-framed JSON records, fsync per append, torn-tail truncation, truncate after commit |
| `document` | A document body and its fields against the mapping, with OpenSearch's errors |
| `date_format` | Whether a value is a date in a field's built-in `format` |
| `update` | `_update` body parsing and the change it makes (merge, upsert, noop) |
| `id` | Id length check, compact document ids from time, process and counter, and random uuids (ADR 0082) |

`crates/edgewit` adds `documents` (`_doc`, `_create`), `update` (`_update`) and `refresh` (`_refresh`). The router state
is `AppState { engine }`; index handlers extract `Arc<Catalog>` from it, document handlers `Arc<Engine>`.

## Bulk (M4, ADR 0007)

`edgewit-core::bulk` parses NDJSON line by line (`Parser`, OpenSearch's request-level errors) and runs a batch of
operations (`execute`), one `Shard::write_batch` per index: one WAL append and fsync per index and batch.
`crates/edgewit` adds `bulk`, which reads the body frame by frame, writes each batch of 1000 operations or 4 MiB
before reading on (backpressure), and renders `took`, `errors` and `items`. `crates/edgewit-bench` is the memory
benchmark (spec §8a, `docs/benchmarks.md`); it is never shipped.

## Search (M5, ADR 0008)

Every document's mapped values are indexed in one tantivy JSON field, `_fields`, by dotted path (`fields`); an index
from before M5 is rebuilt from `_source` when it opens (`store`). `edgewit-core::search` parses the body
(`request`, `query`, `source`, with positions from `json_tree`), compiles a query per shard (`compile`, with fast
column scans in `column`), collects and orders hits (`collect`, `sort`) and counts (`count`). `date_math` resolves
`now-7d/d` style dates. `crates/edgewit` adds `search` (`_search`, `_count`).

## Aggregations (M6, ADR 0009)

`edgewit-core::aggs` parses `aggs` (`request`, `body`), resolves it per shard (`plan`), reads typed `_fields` values
(`values`), collects per shard (`state`, with `tdigest`, `distinct` for `cardinality` (ADR 0020) and `calendar`), reduces the shards (`Reduction`) and renders
the response (`render`). `search::search` runs its `Matching` collector next to the hits collector.
`date_render` writes dates in a field's format. For Grafana (M11, ADR 0027): `extended` renders `extended_stats`;
`pipeline` computes the pipeline aggregations over rendered buckets, with `moving` (OpenSearch's
`MovingFunctions`) and `script` (the arithmetic subset of `moving_fn` and `bucket_script`); `filters` runs each
`filters` bucket as a search, as `top_hits` does.

## Grafana's requests (M11, ADR 0027)

`edgewit-core::field_caps` answers `_field_caps` from the mappings (`crates/edgewit` `field_caps`);
`crates/edgewit` `settings::get_named` serves `GET /{index}/_settings/{name}` and `flat_settings`;
`search::nested` finds the documents that may match a `nested` query (`candidates`), reads their objects into an index in
memory (`objects`, `store::memory`), runs the inner query there and joins its scores (`joined`); `inner_hits` does it
again for the hits shown (ADR 0117). `aggs::nested` parses and checks the `nested` and `reverse_nested` aggregations, and
`aggs::objects` runs them over the objects of each block of documents.

`search::fetch_fields` adds a hit's `fields` and `docvalue_fields` from its `_source`.

## OpenSearch Dashboards' requests (M12 to M14, ADR 0028)

`edgewit-core::mapping::options` keeps the field parameters that change nothing visible and the `nested` marks;
`mapping::dynamic` and `document` follow `dynamic` and `enabled` per object. `search::highlight` (with
`highlight::terms`) marks the matched words of each hit's `_source`; `search::{simple_query_string, phrase_prefix,
constant_score}` parse the queries Dashboards sends; `aggs::zone` gives `date_histogram` its `time_zone`
and `aggs::meta` shows each aggregation's `meta`. `crates/edgewit` adds `filter_path` (a layer over every route),
`resolve` (`_resolve/index`), `cat::{templates, plugins}`, `GET /_mapping`, `GET /_aliases`, `GET /_template`, and
the `_search` URL options in `search::options`.

## Index definitions (M7, ADR 0010)

The M7 token (`crates/edgewit::auth`) was removed in 3.0 (ADR 0038); `crates/edgewit::security` and
`edgewit-security` check internal users instead (M19, ADR 0032), and `security::warnings` holds the startup warnings
about exposure and cleartext passwords. `edgewit-core::definitions` reads `index_definitions_dir` and applies it to the catalog before the bind;
`Catalog::protect` makes those indices undeletable through the API.

## Full-text search (M8, ADR 0011)

`edgewit-core::analysis` tokenizes text as Lucene's analyzers do; `mapping::text` holds a `text` field's analyzers
and multi-fields. `store::text` writes analyzed tokens with positions to the `_text` JSON field and lengths to
`_norms`, through a tokenizer that reads the tokens back. `search::full_text` parses `match` and `match_phrase`, `search::multi_match`
parses and compiles `multi_match` (with `dis_max`), `search::term_pattern` does `prefix` and `wildcard`;
`search::text` compiles them per shard into a `bm25::TextQuery`, which scores as Lucene's BM25 (`sloppy` for
phrases with `slop`); `search::boolean` combines clauses
with Lucene's sums and rewrites; `search::hit_count` applies Lucene's `exists` count shortcut.
`search::query_string` (ADR 0026) parses Lucene's classic syntax (`query_string::syntax`, tree in
`query_string::ast`) and expands it per shard into those same queries; `crates/edgewit` `search::url_query` turns
the `q` URL parameter into a `query_string` body before `_search` or `_count` reads it.

## Data retention (ADR 0012)

`edgewit-core::settings` reads `index.data.retention` and `index.timestamp_field`; `Engine::expire` sweeps every index
with retention (`Shard::expire` → `Store::expire`: count, one `delete_query`, commit, so fully expired segments are
dropped). `edgewit`'s `main` runs it every `retention.check_interval_secs`. `crates/edgewit::settings` serves
`GET`/`PUT /{index}/_settings`; `settings::Update` parses the body and `IndexSettings::update` applies it.

## Index rollups (ADR 0013)

`edgewit-core::rollup` parses and renders jobs; `rollup::jobs` keeps them and their state in `rollups.json`
(`atomic_file::write`, loaded by `Engine::recover`); `Engine::run_rollups` runs due jobs through `rollup::run`
(pages of source aggregations → `_bulk` into the target). `crates/edgewit::rollups` serves `_plugins/_rollup`;
`main` ticks the scheduler every second; `search::run_search` sends searches on rollup targets through
`rollup::search`, which rewrites the request and folds the answer back into the source's shape.

## Aliases, templates and rollover (ADRs 0014, 0015)

`edgewit-core::alias` keeps aliases on their indices in the catalog (`IndexMeta.aliases`), resolves them in index
expressions and picks the write index; `template` holds composable index templates, applied when `PUT /{index}` or a
rollover creates an index; `rollover` checks the conditions and creates the new index and moves the write alias in
one `Catalog::transact`. `crates/edgewit` adds `aliases`, `templates` and `rollover`.

## Index State Management (ADR 0016)

`edgewit-core::ism` parses policies, keeps them and the managed indices in `<data_dir>/ism.json` and steps each
managed index once per `ism.job_interval_secs`, with `rollover` and `delete` as the actions. `crates/edgewit::ism`
serves `_plugins/_ism`.

## More search and document APIs (ADR 0017)

`edgewit-core::aggs::top_hits` and `search::collapse` run as searches per bucket or group; `delete_by_query` deletes
the matches of a query; `index_stats` counts what `_stats` reports. `crates/edgewit` adds `msearch` (`_msearch`),
`delete_by_query` and `stats`.

## Node and cluster APIs (ADR 0019)

`crates/edgewit::node` is the node's identity (config names plus ids from `<data_dir>/node.json`) and holds the
`cluster_settings::Store`; it is router state next to the engine. `nodes` answers `_nodes` and `nodes_stats` `_nodes/stats` (with `/proc` and `fs4` for the machine's figures), `cluster_settings`
`_cluster/settings`, `cat::cluster` `_cat/health`, `_cat/nodes` and `_cat/shards`, `cat::count` `_cat/count` and
`_cat/aliases`, and `mget` `_mget`. `config::cluster` checks the cluster keys; `config::env` reads OpenSearch's
variable names.

## Clustering (ADR 0022)

`crates/edgewit::cluster` runs a node of a cluster when `discovery.type` is `zen`. `cluster::launch` opens Raft
(`edgewit_cluster`), binds and serves the transport (`cluster::transport`, behind `auth::protect` when auth is on),
brings the catalog to the last applied state and spawns `cluster::discovery::run` (probe, bootstrap, join; on the
manager: uuid, own membership, live set) and `cluster::sync::run` (writes the published metadata files, reloads the
catalog, templates and cluster settings, drops deleted indices, and tells the engine its local shards through
`Engine::set_local_shards`). The API it returns is `cluster::route::router`: it classifies each request and runs it
here, on the manager (`as_manager` publishes the result with `sync::publish`), on the node of the document's shard,
split by node (`cluster::bulk`), or on every data node; everything else is the single-node router built with
`app_in_cluster`, whose search handlers fan out through `cluster::search` (shard phase over the transport, postcard
encoded; reduce with `edgewit_core::search::partial`). Health and the `_cat`, `_nodes` and `GET /` handlers read the
`ClusterState` when the router state holds a cluster; `cluster::shards` gathers each node's shard statistics.

Replicas and the rest (ADR 0023): `edgewit_cluster::state::allocation` places primaries and replicas and fails over
to an in-sync replica. In `edgewit-core`, `shard::replica` gives a `Shard` a `Replicator` that receives each batch's
WAL records under the shard's order lock, applies records on a replica (`apply_replicated`), and takes or restores a
whole-shard snapshot; `engine::shards` opens primaries and replica copies, and `engine::peers::Peers` lets jobs reach
the cluster (index sizes, a rollup's aggregations and writes, publishing). In `crates/edgewit::cluster`,
`replication` implements `Replicator` over the transport and runs the recovery loop that copies shards to replicas
not in sync; `mget` splits `_mget` by node; `stats` fans `_nodes/stats` out; `jobs` runs ISM and rollups on the
manager through `jobs::Gateway` (the `Peers` of a cluster node). `voting` answers the voting configuration exclusions,
and `tls::transport` builds the transport's mutual-TLS acceptor and client config.

Balance and replica reads (ADR 0024): `allocation` also settles and starts moves (`Copies::moving`), one at a time,
from the node with the most copies to the one with the fewest. `preference` parses a search's `preference` and picks
a copy of each shard among a `Candidate` list; `cluster::search` plans with it and nodes search their replicas through
`Engine::copy_targets`. `Replicator::refresh` and `Shard::refresh_copies` carry a forced refresh to the replicas
(`cluster::replication::REFRESH`), and `active_shards` implements `wait_for_active_shards` with
`Replicator::active_copies`.

## Copying documents: by query, reindex, snapshots (ADR 0025)

`edgewit-core::delete_by_query` rewrites (`Rewrite::Delete` or `Rewrite::Update`) what a query matches on this node's
primaries; `reindex` reads matches and hands batches of `bulk::Operation`s to a writer, which is `bulk::execute` on a
single node and `Peers::bulk` (the cluster's `_bulk`) in a cluster. `snapshot::Repositories` keeps `repositories.json`
(published with the cluster's metadata) and checks locations against `path.repo`; `snapshot::layout` is a snapshot on
disk (`snapshot.json` and one JSON-lines file per shard); `snapshot::write_primaries` writes this node's primaries
under `Engine::with_snapshot`. In `crates/edgewit`, `snapshots` and `restore` are the APIs; `restore::restore_index`
creates an index (here, or through `Peers::create_index` on the manager) and writes a shard file back through the same
writer as `reindex`. In a cluster `cluster::copy` coordinates the two steps one node does alone: creating `_reindex`'s
destination, and describing a snapshot after every data node wrote its part (`snapshots::PART`).
`cluster::import` moves a single node's indices into the cluster: `prepare` snapshots them into `<data_dir>/import`
before launch, and `run` restores them once the node holds the cluster state.

## Dynamic mapping (ADR 0026)

Every write path calls `Engine::map_dynamic` (`engine::dynamic`) before it checks a document: under `dynamic: true` it
merges the fields `Mappings::dynamic_fields` finds into the catalog, or, in a cluster, sends them to the manager as
a `PUT /{index}/_mapping` through `Peers::put_mapping`, then writes with the index's new mappings.

## Sidecar ingestion (M17, ADR 0030)

`crates/edgewit-sidecar` is an example kept outside the workspace (its own `Cargo.lock`, built and tested only by
hand), a binary configured by environment variables (`config`). `main` picks the
source by subcommand and runs it until SIGTERM or SIGINT (`shutdown`). The sources share one path: `nats` (a durable
JetStream pull consumer) and `iggy` (a consumer whose offsets the Iggy server keeps, per partition, polled over TCP)
turn messages into `bulk::Doc`s with `_id`s from their broker position; `bulk` builds the `create` NDJSON and sorts
each item of the answer into delivered, retry or rejected; `edgewit` sends it with hyper and retries with backoff
(`backoff`) until every document is delivered or rejected, splitting a batch Edgewit refuses as a whole. Only then
does the source acknowledge the messages to its broker.

## Sidecar plugins (ADR 0051)

`config::plugins` parses `plugins.sidecars` into `Sidecar`s (name and `http://host:port`). `plugins::Sidecars` holds
them with a hyper-util client; `plugins::layer` sits inside `security::protect` and forwards a request whose path
`plugins::owner` gives to a sidecar, dropping credentials and hop-by-hop headers and adding `X-Edgewit-User` and
`X-Edgewit-Roles` from the `security::Caller`. `security::require` checks `plugins::action` for those paths instead of
`edgewit_security::action::classify`, through the names `Layer::with_plugins` gives it. `main::protect` wires both.

## Request path

`serve` (hyper-util auto builder: HTTP/1.1 + h2c on one listener, 30 s header-read timeout) → `limits::limit_body`
(413 over `limits.max_body_bytes`) → `pressure::layer` (429 for document writes over
`indexing_pressure.memory.limit`, ADR 0120) → `security::protect` (when `security.enabled`, the default) → `plugins::layer` (when
`plugins.sidecars` is set: `/_plugins/<name>` of a listed sidecar is forwarded to it, ADR 0051) → `app()` router →
handler (a search first waits for its place in `search::pool`, ADR 0125) → `render` (JSON, `?pretty`) or `OpenSearchError`. Unmatched paths and methods go to the router fallbacks in
`error`, which also return `OpenSearchError`. Nothing returns a plain-text or empty error body, except the 401 and the 413, which match OpenSearch's.

## Startup path

The binary's global allocator is mimalloc 3 (`main.rs`, ADR 0029), which reads the page size at runtime.

`main` → `--version` short-circuit → `config::load(args, env)` (errors: stderr, exit 1) → `logging::init(level)` →
`auth::Guard::load` (errors: stderr, exit 1) and the exposure warning → `Catalog::open(data_dir)` (errors: stderr,
exit 1) → `definitions::read_dir` and `apply` when `index_definitions_dir` is set (errors: stderr, exit 1) → `Node::load` (errors: stderr, exit 1) → in a cluster, `cluster::launch::launch`, which first moves a single node's indices aside (`cluster::import::prepare`; errors: stderr, exit 1) → bind `config.bind` → log `listening on <addr>` at info → spawn
recovery (`Engine::recover`; failure: stderr, exit 1) and the refresh scheduler → serve (behind `auth::protect` when auth is enabled) → after serving stops,
`Engine::commit_all` (spec §3 D7).

## Decisions

- [0001](adr/0001-http-stack-and-crate-layout.md) HTTP stack and crate layout
- [0002](adr/0002-errors-and-parameters.md) Structured errors and query parameters
- [0003](adr/0003-configuration-and-logging.md) Configuration and logging
- [0004](adr/0004-openapi-and-docs-page.md) OpenAPI document and docs page
- [0005](adr/0005-index-catalog.md) Index catalog: durable metadata, create-body model, index resolver
- [0006](adr/0006-document-storage-wal-and-recovery.md) Document storage: tantivy and a WAL per index, refresh as commit, recovery
- [0007](adr/0007-bulk-streaming-and-batches.md) `_bulk`: streamed NDJSON, batches with one fsync per index, the memory benchmark
- [0008](adr/0008-search.md) Search: indexed fields, structured queries, sorting and `_count`
- [0009](adr/0009-aggregations.md) Aggregations: Edgewit's own collectors on the indexed fields
- [0010](adr/0010-auth-and-index-definitions.md) Token auth and index definition files
- [0011](adr/0011-full-text-search.md) Full-text search: analyzers, text fields and BM25
- [0012](adr/0012-data-retention.md) Data retention: `index.data.retention`, a sweep that drops whole segments
- [0013](adr/0013-index-rollups.md) Index rollups: `_plugins/_rollup` jobs, run in-process, searched through a rewrite
- [0014](adr/0014-aliases.md) Aliases live on their indices in the catalog
- [0015](adr/0015-rollover.md) Rollover creates the new index and moves the write alias in one catalog commit
- [0016](adr/0016-ism.md) ISM policies: a fixed-interval runner with rollover and delete actions
- [0017](adr/0017-top-hits-and-collapse.md) `top_hits` and `collapse` as searches per group
- [0018](adr/0018-rollup-target-retention.md) A rollup target's timestamp field is its `date_histogram` dimension
- [0019](adr/0019-cluster-identity-and-shards.md) One node with OpenSearch's cluster identity, and indices of several shards
- [0020](adr/0020-cardinality-precision-threshold.md) `cardinality` is exact up to its `precision_threshold`, then a fixed-size sketch
- [0021](adr/0021-tls.md) HTTPS with rustls from PEM files
- [0022](adr/0022-clustering.md) Clustering: a Raft-replicated cluster state, and primaries spread over data nodes
- [0023](adr/0023-replicas-and-cluster-operations.md) Replicas, cluster-wide jobs and APIs, voting exclusions and transport TLS
- [0024](adr/0024-balance-and-replica-reads.md) Balancing copies over the nodes, searches on replicas, and write consistency
- [0025](adr/0025-reindex-snapshots-and-joining.md) Reindex and update by query, `fs` snapshots, and a single node joining a cluster
- [0026](adr/0026-query-string-and-dynamic-mapping.md) `query_string` and `dynamic: true`
- [0027](adr/0027-grafana-data-source.md) What Grafana's OpenSearch data source needs
- [0028](adr/0028-opensearch-dashboards.md) What OpenSearch Dashboards needs
- [0029](adr/0029-allocator.md) mimalloc as the global allocator
- [0030](adr/0030-sidecar-ingestion.md) Sidecar ingestion: a `_bulk` contract and sidecars for NATS JetStream and Apache Iggy
- [0032](adr/0032-security.md) Users, roles and permissions as OpenSearch's security plugin has them
- [0033](adr/0033-hardening-after-the-audit.md) Hardening after the 2.8.1 security audit
- [0034](adr/0034-scroll-and-point-in-time.md) Scroll and point in time
- [0035](adr/0035-opensearch-gaps-after-2-10.md) The OpenSearch gaps closed after 2.10
- [0036](adr/0036-common-terms-and-skipped-blocks.md) Common terms, skipped blocks and numeric sorts
- [0037](adr/0037-counting-aggregations.md) Counting aggregations without the query
- [0038](adr/0038-opensearch-defaults-for-3.md) OpenSearch's defaults for 3.0
- [0039](adr/0039-security-audit-of-3.md) Security audit of 3.0: scrolls belong to their user
- [0040](adr/0040-document-and-field-level-security.md) Document- and field-level security
- [0041](adr/0041-tasks-api.md) The tasks API
- [0042](adr/0042-ingest-pipelines.md) Ingest pipelines without scripts
- [0043](adr/0043-ingest-parsing-processors.md) Ingest processors that parse text
- [0044](adr/0044-analyze-api.md) The analyze API
- [0045](adr/0045-validate-and-explain.md) Validate query and explain
- [0046](adr/0046-sql-queries.md) SQL queries
- [0047](adr/0047-sql-aggregates.md) SQL aggregates and the catalog
- [0048](adr/0048-ppl.md) PPL
- [0049](adr/0049-sql-cursors.md) SQL cursors
- [0050](adr/0050-ql-functions.md) SQL and PPL functions
- [0051](adr/0051-sidecar-plugins.md) Sidecar plugins, and where WebAssembly would fit
