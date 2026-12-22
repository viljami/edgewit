# Edgewit

A small, durable search and analytics server that speaks the OpenSearch REST API, built on
[tantivy](https://github.com/quickwit-oss/tantivy). It is one Rust binary for private networks and edge devices, on
amd64 and arm64 (including the Raspberry Pi 4 and 5).

**Docs, guides and blog:** [viljami.github.io/edgewit](https://viljami.github.io/edgewit/)

## What it does

- **OpenSearch-compatible.** Every endpoint Edgewit implements follows the OpenSearch 3.10.1 documentation: request
  format, response fields, status codes and error types. Existing OpenSearch clients and tools work unchanged for
  that subset. CI runs each compatibility test against a real OpenSearch 3.10.1 and against the Edgewit image, on
  amd64 and arm64.
- **Indices and documents:** explicit mappings (`ip` and `geo_point` included, and dates in Java patterns such as `yyyy/MM/dd HH:mm:ss Z`), dynamic mapping with OpenSearch's `date_detection`, `dynamic_date_formats`, `numeric_detection` and dynamic templates, OpenSearch's mapping limits, `ignore_above`, `index` and `doc_values`, `_doc`, `_create`, `_update`, `_mget`, streamed `_bulk` with
  backpressure, `_delete_by_query`, and indices with several shards, routed as OpenSearch routes them, custom `routing` and `_routing.required` included.
- **Search:** structured and full-text queries (`match`, `match_phrase`, `multi_match`, `match_bool_prefix`, with `fuzziness` for misspelled words, `prefix`, `wildcard`, `regexp`, `fuzzy`, and `query_string` with `/regular expressions/` and `fuzzy~` terms, with stemming in 30 languages, and `nested` with `inner_hits`) scored
  with BM25 as OpenSearch scores them and held to its limits on clauses, terms and regular expressions, sorting, `search_after`, scroll and point in time (with `slice`), `collapse`, `_count`,
  `_msearch`, CIDR terms on `ip` fields, and `geo_bounding_box` and `geo_distance`.
- **Aggregations:** `terms`, `histogram`, `date_histogram`, `range`, `date_range`, `composite`, `multi_terms`, `nested`, `reverse_nested` and metrics including `percentiles`,
  `cardinality` and `top_hits`, with sub-aggregations. A page of `composite` or `multi_terms` out of 630,000 buckets takes about
  [a second](https://viljami.github.io/edgewit/reference/benchmarks/#nested-buckets).
- **Index management:** aliases, hidden indices, composable and component index templates, close and open,
  `_flush` and `_forcemerge`, rollover, Index State Management, index rollups, data
  retention, `_stats`, `_cluster/state`, the cluster, node and `_cat` APIs, and Prometheus metrics at
  `/_prometheus/metrics` under the OpenSearch exporter plugin's names.
- **Clustering:** an elected cluster manager (Raft), primaries and replicas with failover, segment replication
  (`index.replication.type: SEGMENT`: replicas copy the primary's segments instead of indexing), and shard allocation as
  OpenSearch does it: disk watermarks, allocation filters, awareness zones, delayed allocation, catch-up recovery,
  `_cluster/allocation/explain` and `_cluster/reroute`; searches with `collapse`, `top_hits` and `filters`,
  scroll and point in time with `slice`, and `_validate/query` and `_explain`, answered from any node; `_reindex` and
  by-query requests in the background, followed and cancelled from any node with `_tasks`; cross-cluster search: `edge-*:logs-*` searches and counts remote
  clusters, each checking the user with its own roles; and cross-cluster replication: read-only follower indices
  that replay a site's index (`_plugins/_replication`), started by hand or by auto-follow rules for every index a
  pattern matches, with the plugin's follower, leader and auto-follow stats.
- **Backups:** incremental snapshots to `fs`, `s3`, `azure` and `gcs` repositories, with the global state, `_clone`,
  `_status` and `_verify`, and scheduled snapshots with retention (`_plugins/_sm/policies` and ISM's `snapshot`
  action).
- **Exact `terms` counts:** bucket counts are exact on any number of shards, where OpenSearch estimates them: no
  `doc_count_error_upper_bound`, and the same answer on every machine. `cardinality` is exact up to its
  `precision_threshold` (3000 by default, as in OpenSearch) and estimated in fixed memory past it.
- **Hard to knock over:** a search counts the memory of its aggregations and is refused with a 429 before the node
  runs out (`indices.breaker.request.limit`, 60% of the memory by default), document writes past
  `indexing_pressure.memory.limit` (10%) and searches past `thread_pool.search.queue_size` (1000) get OpenSearch's 429, and `search.max_buckets` and the clause
  limit of a whole query are OpenSearch's, errors included.
- **Durable:** every acknowledged write is fsync'd to a write-ahead log first, and recovery replays it after a crash.
- **Compact and fast to load:** documents are stored with zstd and generated ids compress, so the
  [benchmark](https://viljami.github.io/edgewit/reference/benchmarks/)'s logs take less disk than in OpenSearch,
  and `_bulk` loads them faster.
- **A change feed:** `GET /_edgewit/{index}/_changes?since=<cursor>` lists every document change and delete since a
  cursor, so another system can follow an index and keep a copy of it
  ([guide](https://viljami.github.io/edgewit/guides/change-feed/)).
- **Simple to run:** one TOML file or environment variables, index definition files, and an OpenAPI document served
  by the server itself.
- **Access control, on by default as in OpenSearch:** OpenSearch's users, roles, role mappings and action groups with
  the security plugin's REST API, so roles written for OpenSearch work unchanged, changed on any node of a cluster
  (3.45.0); document- and field-level security
  with field masking (`masked_fields` hashed or rewritten by regular expression, 3.45.0), on every node of a cluster
  (3.45.0); API keys for scripts and
  pipelines (`Authorization: ApiKey`, 3.45.0); Dashboards tenants with `tenant_permissions`, each keeping its own saved objects (3.45.0); and its audit log: failed logins,
  refused and granted requests, index changes, reads and writes of the indices and fields you watch for compliance,
  and changes to users, roles and settings, with OpenSearch's field names, in a daily `security-auditlog-*` index here or on another cluster, a webhook, or the
  server log. A client address that fails to log in 10 times within an hour is blocked for 10 minutes,
  as OpenSearch's default failure listener does it.
- **Searches that know their limits:** each stops at its `timeout` with what it found, stops when its client leaves,
  and fails with a 429 before it uses up the memory of the node.
- **Hardened for the edge:** request body, connection and HTTP/2 stream limits on the API and the cluster transport,
  warnings for an open node and for key files others can read, and a Debian 13 image pinned by digest.

The full list of endpoints, and the few places where Edgewit differs from OpenSearch on purpose, is on the
[compatibility page](https://viljami.github.io/edgewit/reference/compatibility/).

Edgewit runs as one node or as a cluster. It serves HTTPS itself from a PEM certificate and key. What it does not do
yet is listed in [`docs/opensearch-gaps.md`](docs/opensearch-gaps.md).

## Quick start

```sh
export EDGEWIT_PASSWORD='changeme-Correct-Horse-7'   # pick your own strong password
docker run -d --name edgewit -p 9200:9200 -v edgewit-data:/data \
  -e OPENSEARCH_INITIAL_ADMIN_PASSWORD="$EDGEWIT_PASSWORD" ghcr.io/viljami/edgewit:latest
curl -u "admin:$EDGEWIT_PASSWORD" localhost:9200
```

Then follow the [quick start](https://viljami.github.io/edgewit/getting-started/quick-start/), or see
[installation](https://viljami.github.io/edgewit/getting-started/installation/) to build from source.

Releases are listed in [`CHANGELOG.md`](CHANGELOG.md) and on
[GitHub](https://github.com/viljami/edgewit/releases). `latest` is the newest release, `main` the newest build of
`main`.

## Building from source

Needs Rust (the version in `rust-toolchain.toml`) and, for the image and end-to-end tests, Docker.

```sh
make lint test   # fmt, clippy pedantic, the 500-line limit, unit tests
make image       # the container image
make e2e         # end-to-end tests against the image
make oracle      # the compatibility tests against a real OpenSearch
```

## Repository layout

| Path | What |
|---|---|
| `crates/edgewit-core` | The library: indices, durable writes, search, aggregations. No HTTP |
| `crates/edgewit` | The server: the OpenSearch HTTP API, configuration and security |
| `crates/edgewit-security` | Users, roles and permissions as OpenSearch's security plugin has them |
| `crates/edgewit-e2e` | Compatibility and end-to-end tests, run against OpenSearch and Edgewit |
| `crates/edgewit-bench` | Memory and comparison benchmarks ([`docs/benchmarks.md`](docs/benchmarks.md)) |
| `docs/spec.md` | What Edgewit builds |
| `docs/architecture.md`, `docs/adr/` | How the code is laid out, and why |
| `docs/workflow.md` | How it is built: an agent workflow with role boundaries and CI gates |
| `site/` | The website ([`site/README.md`](site/README.md)) |

## Contributing

Questions and ideas go to [GitHub Discussions](https://github.com/viljami/edgewit/discussions), bugs to
[issues](https://github.com/viljami/edgewit/issues). Please report security issues privately through
[GitHub's vulnerability reporting](https://github.com/viljami/edgewit/security/advisories/new). See
[contributing](https://viljami.github.io/edgewit/project/contributing/) and the
[roadmap](https://viljami.github.io/edgewit/project/roadmap/).

## License

[MIT](LICENSE)
