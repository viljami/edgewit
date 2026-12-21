---
title: Roadmap
description: What is done, what comes next, and what waits for you to tell us you need it.
---

Edgewit's plan is public, and the order is open to discussion. If something here matters to you, or something
missing does, say so in [GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the
order of the later items.

## Done

- The OpenSearch-compatible single node: indices, explicit mappings, documents, `_bulk`, search, aggregations and full
  text, tested against OpenSearch 3.10.1 on amd64 and arm64.
- Durable writes with a write-ahead log, crash recovery and graceful shutdown.
- Index definition files, and token auth (Bearer and Basic) until 3.0 replaced it with users and roles.
- Aliases, index templates, rollover, `_msearch`, `_mget`, `_delete_by_query`, `_stats`, data retention, index
  rollups and Index State Management.
- Indices with several shards, routed as OpenSearch routes them, and the cluster and node APIs (`_nodes`,
  `_cluster/settings`, `_cat/health`, `_cat/nodes`, `_cat/shards`). See the
  [compatibility page](../../reference/compatibility/).
- **Clustering:** discovery and an elected cluster manager (Raft), primaries and replicas spread over data nodes,
  failover to an in-sync replica without losing acknowledged writes, `_mget`, `_stats`, ISM and rollups across the
  cluster, voting exclusions, and mutual TLS between nodes. See
  [Clustering is here](../../blog/clustering-is-here/). Copies move onto nodes that join, searches read replicas,
  and a single node's data moves into the cluster it joins.
- `_reindex`, `_update_by_query`, and snapshots and restore to a file system repository.
- `query_string` and `?q=` searches, and `dynamic: true` mappings. See
  [Search like a shell, map like OpenSearch](../../blog/query-string-and-dynamic-mappings/).
- **Grafana:** its OpenSearch data source works end to end, for dashboards, Explore and alerting, and CI tests it
  against a real Grafana. See [Grafana dashboards on Edgewit](../../blog/grafana-on-edgewit/).
- **OpenSearch Dashboards:** it starts on Edgewit and keeps its saved objects there; Discover (with highlighting),
  visualizations, TSVB, Timeline and dashboards work, and CI tests it against a real Dashboards. See
  [OpenSearch Dashboards on Edgewit](../../blog/opensearch-dashboards-on-edgewit/).
- **A faster allocator:** mimalloc replaced the C library's allocator, nearly doubling `_bulk` throughput with less
  memory, and runs unchanged on 4K, 16K (Raspberry Pi 5) and 64K-page kernels. See
  [Allocators and Edgewit](../../blog/allocators-and-edgewit/).
- **A `_bulk` contract for streaming producers:** batch sizes, ordering, retries, stable `_id`s that make a retry
  harmless, and how per-item errors and backpressure come back. See [Streaming data in](../../guides/ingestion/).
  An example sidecar for [NATS JetStream](https://docs.nats.io/nats-concepts/jetstream) and
  [Apache Iggy](https://iggy.apache.org/) follows it in the repository; it is not shipped with Edgewit.
- Nine rounds of performance work, among them columnar aggregations, block-max skipping for BM25, block min/max for
  sorts and histograms, and faster phrases and wildcards. Edgewit now serves more requests per second than OpenSearch
  in our benchmark. See [Edgewit, OpenSearch and Quickwit](../../blog/edgewit-opensearch-quickwit/).
- **Security hardening** after an audit of 2.8.1: body limits and chunked shard copies on the cluster transport, no
  moving a live node's address through a join, a lockout for clients that fail to log in, HTTP/2 and connection
  limits, warnings for short tokens and exposed key files, symbolic-link-safe snapshot locations, and a Debian 13
  image pinned by digest. `search.max_buckets` set through `_cluster/settings` now takes effect.
- **A test-strength audit:** partial matches on error texts that clients see now assert the whole text, and two
  redacted snapshots that hid wording different from OpenSearch's were fixed and pinned against OpenSearch.
- **More of OpenSearch (2.11):** scroll and point in time, close and open, `_flush`, `_forcemerge` and
  `_cache/clear`, component templates, nine more `_cat` endpoints, `_cluster/state`, per-index health, the `ip` and
  `geo_point` types (with CIDR terms, `geo_bounding_box` and `geo_distance`), and the `composite` and `date_range`
  aggregations.
- **Faster searches (2.12):** one-word `match`, `match` with `AND` and numeric sorts skip more, the
  `multi_terms` aggregation, and aggregations over every document count without running a query. Against OpenSearch
  and Quickwit on the same data, see [Edgewit, OpenSearch and Quickwit](../../blog/edgewit-opensearch-quickwit/).

- **OpenSearch's security switches (2.13):** `DISABLE_SECURITY_PLUGIN`, `plugins.security.disabled` and
  `OPENSEARCH_INITIAL_ADMIN_PASSWORD` work as in OpenSearch's image, and startup warns about what 3.0 changes.
- **Edgewit 3.0: OpenSearch's defaults.** Security is on by default and `GET /` and `_cluster/health` need
  credentials, as in OpenSearch; the 2.x token is removed; new indices default to `dynamic: true`. See
  [Edgewit 3.0](../../blog/edgewit-3/) and [Upgrading to 3.0](../upgrading-to-3/).
- **A security audit of 3.0 (3.0.1):** a scroll now belongs to the user who opened it, as in OpenSearch, so another
  user cannot page through it by guessing its id; only the exact security health path answers without credentials.
- **Document- and field-level security (3.1.0):** a role's `dls` query and `fls` fields limit what its users read, in
  searches, counts, scrolls, gets and `_field_caps`, as in OpenSearch. See
  [Users and roles](../../guides/users-and-roles/#document--and-field-level-security).
- **The tasks API (3.2.0):** `_reindex`, `_delete_by_query` and `_update_by_query` can run in the background with
  `wait_for_completion=false`, and `_tasks` follows and cancels them, as in OpenSearch.
- **Ingest pipelines (3.3.0):** stored pipelines, `_simulate`, `?pipeline=` on writes and `_bulk`, default and final
  pipelines, and 23 processors such as `set`, `rename`, `convert`, `date`, `split`, `gsub`, `json` and `foreach`.
  Scripts and `if` are refused. See [Streaming data in](../../guides/ingestion/#ingest-pipelines).
- **Ingest processors that parse text (3.4.0):** `grok` with OpenSearch's 312 patterns and
  `GET /_ingest/processor/grok`, `dissect`, `kv`, `csv`, `html_strip`, `date_index_name`, `fingerprint` and
  `community_id`, and `dest.pipeline` in `_reindex`.
- **The analyze API (3.5.0):** `_analyze` shows the tokens of a text, with the built-in analyzers, a field's analyzer,
  or a tokenizer and filters, as OpenSearch answers it.
- **Validate query and explain (3.6.0):** `_validate/query` shows whether a query is valid and how Lucene sees it, and
  `_explain` shows how a document's score is computed, with OpenSearch's BM25 explanation.
- **SQL queries (3.7.0):** `_plugins/_sql` runs `SELECT ... FROM ... WHERE ... ORDER BY ... LIMIT`, answered as
  OpenSearch's SQL plugin answers it, in `jdbc`, `csv` or `raw`.
- **SQL aggregates (3.8.0):** `GROUP BY` with `count`, `sum`, `avg`, `min` and `max`, `HAVING`, and `SHOW TABLES`
  and `DESCRIBE` to list indices and their fields.
- **PPL (3.9.0):** `_plugins/_ppl` runs pipelines such as `source=logs | where status >= 500 | stats count() by host`
  with `where`, `fields`, `sort`, `head`, `rename` and `stats`.
- **SQL cursors (3.10.0):** `fetch_size` pages large SQL answers behind a cursor, as JDBC and ODBC drivers read them.
- **SQL and PPL functions (3.11.0):** computed SQL columns such as `upper(host)` and `bytes / 1024`, and PPL's
  `eval`, `dedup`, `top` and `rare`.
- **Audit logs (vNEXT):** failed logins, refused and granted requests and index changes, recorded as OpenSearch's
  security plugin records them, into a daily `security-auditlog-*` index, standard output or the server log, with
  `audit.yml` and the audit API. See [Users and roles](../../guides/users-and-roles/#audit-logs).

## Next

- **Mappings that tune themselves, and more of `query_string`.** In five milestones, each usable on its own:
  1. Java date patterns in a date field's `format`, such as `yyyy/MM/dd HH:mm:ss Z` (done in 3.35.0).
  2. `date_detection`, `dynamic_date_formats` and `numeric_detection` (done in 3.36.0). Numeric detection stays off
     by default, as in OpenSearch; one catch-all index template turns it on.
  3. Dynamic templates: map new fields by name, path or detected type, with `strict_allow_templates` and
     `false_allow_templates` (done in 3.37.0).
  4. Regular expressions (`/regex/` and the `regexp` query, done in 3.38.0) and fuzzy terms (`term~2` and the
     `fuzzy` query, done in 3.39.0) in `query_string`.
  5. A Prometheus metrics endpoint, `GET /_prometheus/metrics` (done in 3.40.0).
- **The rest of OpenSearch's security plugin,** one release each: compliance audit (security changes, watched reads
  and writes, settings changes, webhook and remote sinks), field masking, API keys, document- and field-level security
  in a cluster, and Dashboards tenants.
- **Tail latency under load.** Edgewit's throughput is ahead, but its p99 with many clients is higher than
  OpenSearch's: the slowest searches hold up the rest.
- **`match` with `AND`.** The one search of the comparison where OpenSearch is still ahead, by about 5%.
- **Ingest speed.** OpenSearch still loads the comparison's data faster.
- **Performance and size targets,** after the comparison: hard memory, image size and latency targets, set from the
  benchmark data and enforced in CI.

## Later, if you need it

These are designed or sketched, and wait for users who need them:

- **More clustering.** Balancing by shard size and disk space, and stream-fed replicas (stream-fed nodes behind a search router). Tell us
  which you need.
- **A change feed** (`_changes` from a `_seq_no`), so other systems can follow an index.
- **WebAssembly transforms** in the sidecar, for custom per-message code without rebuilding anything.
- **More of OpenSearch:** `nested` fields as separate documents (today a `nested` field is stored as an object).
