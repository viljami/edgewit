# Edgewit — Product Specification (draft v0.2)

> Status: **draft**. Items marked **[Q#]** are open questions, listed at the end.
> This document is what every task definition is checked against. Changing it needs a human.

## 1. What Edgewit is

Edgewit is a single-node search and analytics engine built on [tantivy](https://github.com/quickwit-oss/tantivy). It speaks a **subset of the OpenSearch REST API**. Every endpoint it implements behaves as OpenSearch documents it, so existing OpenSearch clients and tools work unchanged for that subset.

It ships as:

1. **`edgewit-core`**, a Rust library: index lifecycle, durable writes, search, aggregations. No HTTP.
2. **`edgewit`**, the server binary: the OpenSearch-compatible HTTP API, configuration and auth on top of `edgewit-core`.

It is built for private networks (VPC, LAN, edge devices such as the Raspberry Pi 4/5). It is **not** meant to be exposed to the public internet as is.

### OpenSearch is the source of truth

- For every implemented endpoint, the request format, response fields, status codes and error `type` values follow the [OpenSearch documentation](https://docs.opensearch.org/latest/api-reference/). The reference version is the one CI tests against (currently **3.10.1**).
- An endpoint that is **not** implemented returns OpenSearch's error shape with status 400 or 405, and the type tells the client it is not supported. It never returns a silently different behavior.
- **Proof:** compat tests (`crates/edgewit-e2e/tests/compat`) run in CI against real OpenSearch **and** against Edgewit. A compat test that fails on real OpenSearch is a wrong test.

### Non-goals (v1)

- Clustering, replication, shards and replicas. Responses report one shard.
- TLS termination. Put a reverse proxy in front if it is needed.
- Multi-tenancy and per-user permissions.
- Scripts (Painless), ingest pipelines, aliases, templates.
- Plugins. They come after v1; see §9.
- Changing a mapping after an index is created, beyond what §4 allows.

## 2. Hard constraints

| ID | Constraint | How CI proves it |
|----|-----------|------------------|
| C1 | No jemalloc, in any form. It crashes on 16K-page Raspberry Pi 5 kernels. Use the system allocator. | `cargo deny check bans` (`deny.toml`) |
| C2 | Runs on `linux/amd64` and `linux/arm64` only. | Unit, integration and e2e tests run on native amd64 and arm64 runners against the image that is published |
| C3 | The image size is monitored. A PR that grows the image more than 10 % needs a size investigation (by the reviewer) and a human maintainer's approval label. There is no absolute budget yet; optimizing comes after the system works. | `image` job, `size-gate.sh`; size is reported in the summary of every CI run |
| C4 | Memory: stable on a 2 GB device **[Q3]**. | e2e runs under `--memory 1g` (to be tightened) |
| C5 | Every `.rs` file has 500 lines or fewer, tests included. One module per file. | `lint.sh` |
| C6 | Clippy pedantic is clean on all targets, tests included. There are no lint suppressions, and no `unsafe`. | `lint.sh` |
| C7 | Every endpoint that is implemented behaves as in OpenSearch. | `oracle` job plus e2e against the image |

## 3. Durability contract (the core promise)

An **operation** is an index, create, update or delete of one document. An operation is **acknowledged** when the server has returned a success status for it: an HTTP 2xx response, or for `_bulk`, a per-item success.

- **D1.** An operation is acknowledged only after it has been appended to the index's write-ahead log (WAL) **and** the WAL has been fsync'd. This matches OpenSearch's default `index.translog.durability: request`. Concurrent requests may share one fsync (group commit).
- **D2.** After any restart, including `kill -9` and power loss, every acknowledged operation is applied once recovery finishes. Unacknowledged operations may or may not be applied.
- **D3.** On startup, recovery replays the WAL from the last tantivy commit. Until recovery is done, `GET /_cluster/health` reports `red` and the document APIs return 503.
- **D4.** Every WAL record carries a CRC. A torn or partial record at the tail is discarded and logged. It was never acknowledged, so D2 still holds.
- **D5.** A WAL segment is deleted only after the tantivy commit that covers it has been fsync'd.
- **D6.** Visibility follows OpenSearch:
  - Operations become searchable within `index.refresh_interval` (default `1s`).
  - `?refresh=true` makes them searchable before the response returns.
  - `?refresh=wait_for` waits for the next refresh.
  - `GET /{index}/_doc/{id}` is real-time: it sees acknowledged operations immediately.

**Proof:** a crash test streams writes, `kill -9`s the container at random points over N iterations, restarts it, and asserts that every acknowledged `_id` is present with its last acknowledged `_source`.

## 4. Data model (OpenSearch mappings subset)

- An index is defined by an OpenSearch [create index](https://docs.opensearch.org/latest/api-reference/index-apis/create-index/) body: `settings` and `mappings`. The **same JSON** is used by `PUT /{index}` and by index definition files (§6).
- Field types **[Q4]**: `text`, `keyword`, `long`, `integer`, `short`, `byte`, `double`, `float`, `boolean`, `date`, and `object` (flattened to dotted paths).
- `mappings.dynamic` **[Q11]**: `strict` (reject unknown fields) and `false` (store unknown fields in `_source` but don't index them) are supported. For `true`, the OpenSearch default, the options are: support it by indexing unmapped fields into a tantivy JSON field, or return an error for it in v1.
- New fields may be added to the mapping of an existing index (`PUT /{index}/_mapping`). Changing the type of an existing field returns OpenSearch's `illegal_argument_exception`.
- `_source` is always stored. `_update` needs it.
- `_id`: given by the client, or generated (OpenSearch-style random id) when the client gives none.
- `_version` and `_seq_no` / `_primary_term` are returned as in OpenSearch: `_version` counts per document, and `_seq_no` is a per-index counter.
- Index names follow OpenSearch's rules: lowercase; none of `\ / * ? " < > | , #` or spaces; must not start with `-`, `_` or `+`; must not be `.` or `..`; at most 255 bytes.

## 5. API (OpenSearch subset, v1)

| Method & path | OpenSearch API |
|---|---|
| `GET /` | Cluster info (name, `version.number` **[Q12]**, tagline). Clients probe this. |
| `GET /_cluster/health` | Cluster health (`green`, or `red` while recovering) |
| `PUT /{index}` · `DELETE /{index}` · `GET /{index}` · `HEAD /{index}` | Create, delete, get and check an index |
| `PUT /{index}/_mapping` · `GET /{index}/_mapping` | Put mapping (add fields only), get mapping |
| `GET /_cat/indices` | List indices (`?format=json` supported) |
| `PUT\|POST /{index}/_doc/{id}` | Index a document (create or replace) |
| `POST /{index}/_doc` | Index with a generated `_id` |
| `PUT\|POST /{index}/_create/{id}` | Create only; 409 `version_conflict_engine_exception` if it exists |
| `GET /{index}/_doc/{id}` · `HEAD /{index}/_doc/{id}` | Get a document; check it exists |
| `DELETE /{index}/_doc/{id}` | Delete a document |
| `POST /{index}/_update/{id}` | **Partial update**: `doc` (merged into `_source`), `upsert`, `doc_as_upsert`, `detect_noop`. 404 `document_missing_exception` if the document is missing and there is no upsert. `script` returns 400. |
| `POST /_bulk` · `POST /{index}/_bulk` | NDJSON with `index`, `create`, `update` and `delete` actions; per-item results |
| `GET\|POST /{index}/_search` | Search (below) |
| `GET\|POST /{index}/_count` | Count |
| `POST /{index}/_refresh` | Refresh |

**About partial updates:** OpenSearch has no `PATCH` method. Partial updates go through `POST /{index}/_update/{id}`, so Edgewit does the same.

**Search (v1 subset) [Q6]:**

- Queries: `match_all`, `match`, `match_phrase`, `term`, `terms`, `range`, `exists`, `bool` (`must`, `should`, `must_not`, `filter`), `query_string`.
- Paging and sorting: `from`/`size`, `sort` (by field or `_score`), `_source` filtering, `track_total_hits`.
- **Aggregations:** tantivy implements an Elasticsearch-compatible aggregation format. Pass the request through to it and adjust the response only where the oracle tests show differences. Covered: `terms`, `histogram`, `date_histogram`, `range`, `avg`, `min`, `max`, `sum`, `stats`, `value_count`, `percentiles`, `cardinality`, and nesting.

**HTTP:**

- One port (9200) serves HTTP/1.1 and **h2c** (HTTP/2 cleartext with prior knowledge), with keep-alive.
- `_bulk` request bodies are streamed with backpressure, so a large bulk never sits fully in memory.
- Errors use OpenSearch's shape: `{"error": {"root_cause": [...], "type": "...", "reason": "..."}, "status": N}`.

## 6. Configuration

- One TOML file, passed with `--config <path>` or `EDGEWIT_CONFIG`. Precedence: defaults < file < `EDGEWIT_*` environment variables.
- Keys:
  - `bind` (default `0.0.0.0:9200`)
  - `data_dir`
  - `index_definitions_dir`
  - `writer_memory_mb` (per index; tantivy's minimum is 15)
  - `limits.max_body_bytes`
  - `limits.max_concurrent_streams`
  - `log.level`
  - `auth.*`
- **Auth:**
  - Disabled by default.
  - When `auth.enabled = true`, every endpoint except `GET /` and `GET /_cluster/health` needs a valid token.
  - The token comes from `auth.token_file` or `EDGEWIT_AUTH_TOKEN`, never from the config file itself, and is compared in constant time.
  - Accepted forms **[Q8]**: `Authorization: Bearer <token>`, and HTTP Basic with any user name and the token as password (most OpenSearch clients only offer Basic).
  - With auth disabled on a non-loopback bind address, the server logs a startup warning.
- **Index definition files:**
  - Each `{name}.json` in `index_definitions_dir` holds an OpenSearch create-index body. The index is created at startup if it is missing.
  - If the existing mapping differs in a way the mapping rules don't allow, startup fails with a clear error. Fields that were added are applied.
  - `DELETE` on an index defined by a file returns 400 **[Q9]**.

## 7. Code and test rules

- A Cargo workspace with three crates: `crates/edgewit-core`, `crates/edgewit` and `crates/edgewit-e2e` (tests only).
- One module per file, 500 lines or fewer. Unit tests go in a sibling `<module>/tests.rs`, declared with `#[cfg(test)] mod tests;`.
- Test layers:

  | Layer | Where | Runs against |
  |---|---|---|
  | Unit | `<module>/tests.rs` | one module |
  | Integration | `crates/*/tests/` | library API, in-process server |
  | Compat e2e | `crates/edgewit-e2e/tests/compat` | real OpenSearch (oracle) **and** the Edgewit image, amd64 + arm64 |
  | Edgewit e2e | `crates/edgewit-e2e/tests/edgewit` | the Edgewit image: durability, auth, config |
  | Crash | in Edgewit e2e | the §3 proof |
  | Mutation | `cargo mutants --in-diff` | changed code (red-team step) |

- Prefer the simplest design that passes the acceptance tests. Before writing something new, reuse tantivy features (aggregations, query parsing).

## 8. Delivery

- Images go to `ghcr.io/viljami/edgewit` for `linux/amd64` and `linux/arm64`. Each architecture is built and tested natively, then combined into one multi-arch tag.
- Tags:
  - `factory` and `sha-…` on the factory branch;
  - `latest` and the Cargo version on `main`;
  - semver on `v*` tags.
- Nothing is published unless every gate passed.

## 9. Later (after v1, each needs its own spec section)

- Plugin system. Candidate extension points: analyzers/tokenizers, ingest transforms, auth providers. The mechanism gets decided in an ADR.
- Retention and ILM-like rollover, snapshots, aliases, `_msearch`, `_delete_by_query`, a metrics endpoint.

## Answered

- **Q1:** arm64 only, no armv7.
- **Q2:** no absolute size budget yet. Size is monitored, and growth over 10 % needs a human (C3).
- **Q5:** partial updates through `POST /{index}/_update/{id}`, because OpenSearch has no `PATCH`.
- **Q7:** OpenSearch compatibility is required for every endpoint that is implemented.

## Open questions

- **Q3:** what is the memory target? The old project used < 150 MB RSS at idle and under a steady ingest rate.
- **Q4:** is this the right field type list? Are `ip`, `nested` or `geo_point` needed in v1?
- **Q6:** is the query list in §5 right for v1? `query_string` is the most work; is it needed?
- **Q8:** should both Bearer and Basic auth be accepted?
- **Q9:** should the API be able to delete indices that come from definition files?
- **Q10:** what are the performance targets on a Pi (ingest docs/sec, p95 search latency at N million docs)?
- **Q11:** should `dynamic: true` (OpenSearch's default) be supported in v1, or rejected?
- **Q12:** which `version.number` should `GET /` report? Some clients choose their protocol from it; reporting `3.10.1` maximizes compatibility.
- **Q13:** should writes to a missing index auto-create it, as OpenSearch's `action.auto_create_index` does by default? Proposed: off by default, configurable.
