# Edgewit — Product Specification (draft v0.1)

> Status: **draft**. Items marked **[Q#]** are open questions listed at the end.
> Once all are resolved this document is the source every task definition is checked against.

## 1. What Edgewit is

Edgewit is a single-node search and analytics engine built on [tantivy](https://github.com/quickwit-oss/tantivy).
It ships as:

1. **`edgewit-core`**, a Rust library crate: index lifecycle, durable writes, search, aggregations. No HTTP.
2. **`edgewit`**, a server binary crate: an HTTP/2 API, configuration and auth on top of `edgewit-core`.

It is built for private networks (VPC, LAN, edge devices such as Raspberry Pi 4/5). It is **not** meant to be exposed to the public internet as is.

### Non-goals (v1)

- Clustering, replication and sharding across nodes.
- TLS termination. Put a reverse proxy in front if it is needed.
- Multi-tenancy and per-user permissions.
- Plugins. They come after v1; see §9.
- Changing the schema of an existing index. Create a new index instead.

## 2. Hard constraints

| ID | Constraint | How CI proves it |
|----|-----------|------------------|
| C1 | No jemalloc, in any form: no `tikv-jemallocator`, `jemallocator` or `tikv-jemalloc-sys`, directly or transitively. jemalloc built for 4K pages crashes on 16K-page Raspberry Pi 5 kernels. Use the system allocator. | `cargo deny check bans` with these crates banned |
| C2 | Runs on `linux/amd64` and `linux/arm64` **[Q1: armv7?]** | e2e suite runs against each image on a native runner of that architecture, not only QEMU |
| C3 | Container image is smaller than Quickwit's | CI records both compressed sizes and fails if Edgewit's is not under an absolute budget **[Q2: budget, e.g. 40 MB]** |
| C4 | Memory: stable on a 2 GB device **[Q3: keep the old 150 MB RSS target?]** | e2e runs under a `--memory` limit |
| C5 | Every `.rs` file ≤ 500 lines, tests included | CI script |
| C6 | `cargo clippy --all-targets --all-features -- -D warnings -W clippy::pedantic` is clean | CI |
| C7 | `cargo fmt --check` is clean; `#![forbid(unsafe_code)]` in both crates | CI |

## 3. Durability contract (the core promise)

Definitions: an **operation** is an insert, upsert or delete of one document. An operation is **acknowledged** when the server has returned a 2xx response for the request that carried it.

- **D1.** An operation is acknowledged only after it has been appended to the index's write-ahead log (WAL) **and** the WAL has been fsync'd (`fdatasync`). Concurrent requests may share one fsync (group commit).
- **D2.** After any restart, including `kill -9` and power loss, every acknowledged operation is applied once recovery finishes. Unacknowledged operations may or may not be applied.
- **D3.** Startup recovery replays the WAL from the last tantivy commit checkpoint (opstamp). The server accepts no requests until recovery is complete. `/health/ready` reports this.
- **D4.** Every WAL record carries a CRC. A torn or partial record at the tail is discarded and logged. It was never acknowledged, so D2 still holds.
- **D5.** A WAL segment is deleted only after the tantivy commit that covers it has been fsync'd.
- **D6.** Visibility: acknowledged operations become searchable within `refresh_interval` (default 1 s). A write request may pass `?refresh=wait_for` to return only once its operations are searchable.

**Proof:** a crash test streams writes, `kill -9`s the server at random points over N iterations, restarts it, and asserts that every acknowledged document ID is present with its last acknowledged value.

## 4. Data model

- An index has a **definition**: name, fields (name, type, options) and settings. The same format is used through the API and in definition files.
- Field types: `text`, `keyword`, `i64`, `u64`, `f64`, `bool`, `datetime`, `json` **[Q4: confirm list]**.
- Every document has an `_id` (string). The server generates a ULID if the client gives none.
- **Update means replace by `_id`** (a tantivy delete-term plus add, applied atomically in one opstamp). Partial updates are **[Q5]**.
- Index names: `[a-z0-9][a-z0-9_-]{0,63}`.

## 5. API (HTTP/2)

- One port serves **h2c** (HTTP/2 cleartext with prior knowledge) and HTTP/1.1. Connections are kept alive.
- Request bodies stream with backpressure. Bulk ingestion uses NDJSON over a single long-lived stream.
- All errors share one JSON shape: `{"error": {"code": "...", "message": "..."}}`.
- Size and concurrency limits come from the config.

| Method & path | Purpose |
|---|---|
| `GET /health/live`, `GET /health/ready` | Liveness; readiness (false during recovery) |
| `GET /indices` | List indices |
| `PUT /indices/{name}` | Create an index from a definition (409 if it exists) |
| `GET /indices/{name}` | Definition plus stats |
| `DELETE /indices/{name}` | Delete an index and its data |
| `PUT /indices/{name}/docs/{id}` | Insert or replace one document |
| `POST /indices/{name}/docs` | Insert one document with a generated `_id` |
| `DELETE /indices/{name}/docs/{id}` | Delete one document |
| `GET /indices/{name}/docs/{id}` | Fetch by `_id` |
| `POST /indices/{name}/bulk` | Streamed NDJSON of insert/upsert/delete operations; per-line results streamed back |
| `POST /indices/{name}/search` | Query, sort, paging and aggregations |

- **Query language [Q6]:** proposed — tantivy's query-string syntax plus a small JSON DSL (`match`, `term`, `range`, `bool`).
- **Aggregations:** take tantivy's Elasticsearch-compatible aggregation JSON (`terms`, `histogram`, `date_histogram`, `range`, `avg`, `min`, `max`, `sum`, `stats`, `percentiles`, `cardinality`) and pass it through unchanged. This is the simplest option: no new DSL to build or test.
- **OpenSearch compatibility [Q7]:** the old Edgewit mimicked an OpenSearch subset (`/_bulk`, `/_search`, port 9200). The paths above are a clean, simpler design. If compatibility matters, add it later as a thin adapter module.

## 6. Configuration

- One TOML file, passed with `--config <path>` or `EDGEWIT_CONFIG`. Precedence: defaults < file < `EDGEWIT_*` environment variables.
- Keys: `bind` (default `0.0.0.0:9200`), `data_dir`, `refresh_interval`, `writer_memory_mb` (per index; tantivy's minimum is 15 MB), `limits.max_body_bytes`, `limits.max_concurrent_streams`, `log.level`, `index_definitions_dir`, `auth.*`.
- **Auth:** disabled by default. When `auth.enabled = true`, every endpoint except `/health/*` needs `Authorization: Bearer <token>`. The token comes from `auth.token_file` or `EDGEWIT_AUTH_TOKEN`, never from the config file itself **[Q8]**, and is compared in constant time. With auth disabled on a non-loopback bind address, the server logs a startup warning.
- **Definition files:** every `*.toml` file in `index_definitions_dir` defines one index, created at startup if missing. If an existing index's definition differs from its file, startup fails with a clear error. Indices defined by files cannot be deleted through the API (409) **[Q9]**.

## 7. Code and test rules

- A Cargo workspace with `crates/edgewit-core` and `crates/edgewit`. Lints are set once in `[workspace.lints]`.
- One module per file. Unit tests go in a sibling file (`foo.rs` declares `#[cfg(test)] mod tests;` and the tests live in `foo/tests.rs`), so the 500-line limit applies to code and tests separately.
- Test layers:
  1. **Unit:** each module on its own.
  2. **Integration:** `crates/*/tests/`, through the library API and an in-process server.
  3. **E2E:** against the built container image, on each architecture.
  4. **Crash:** the durability proof in §3.
  5. **Mutation:** `cargo-mutants` on `edgewit-core`, to catch weak tests.
- Prefer the simplest design that passes the acceptance tests. Add a dependency only if it removes more code than it adds risk, and record that reasoning in the PR.

## 8. Delivery

- Images published to `ghcr.io/viljami/edgewit` for `linux/amd64` and `linux/arm64`, as the existing workflow already does.
- A release is published only if every test layer passed on both architectures.

## 9. Later (after v1, each needs its own spec section)

- A plugin system. Candidate extension points: analyzers/tokenizers, ingest transforms, auth providers. The mechanism (compile-time features, WASM, or dynamic loading) gets decided in an ADR.
- Retention and TTL, snapshots, OpenSearch adapter, metrics endpoint.

## Open questions

- **Q1** — Is `linux/arm/v7` (32-bit Pi) needed, or only arm64?
- **Q2** — What is the absolute image size budget? Proposed: ≤ 40 MB compressed, with a distroless/static runtime image.
- **Q3** — What is the memory target: keep < 150 MB RSS at idle and under a steady ingest rate, or set another?
- **Q4** — Is this the right list of field types? Are fast fields and stored fields set per field?
- **Q5** — Are partial document updates (merge-patch) needed in v1?
- **Q6** — Which query language: query-string, a JSON DSL, or both?
- **Q7** — Does OpenSearch API compatibility matter for v1 (for example, for Grafana, Vector or Fluent Bit clients)?
- **Q8** — Is a single static bearer token enough, or should several named tokens be supported?
- **Q9** — Can the API delete or modify indices that come from definition files?
- **Q10** — What are the performance targets for the Pi (ingest rate in docs/sec, p95 search latency on N million docs)?
