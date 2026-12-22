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
  `_validate/query` no longer shows a restricted user the `dls` filter of their role (3.55.0).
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
- **Sidecar plugins (3.12.0):** a separate process, in any language, can own a path under `/_plugins`; Edgewit signs
  the caller in, checks their permission and forwards the request. See [Plugins](../../guides/plugins/).
- **Clusters that survive a reboot (3.12.0 to 3.14.0):** a node that leaves keeps its replicas for
  `index.unassigned.node_left.delayed_timeout` (1 minute by default), a returning replica gets only the writes it
  missed instead of a whole copy, and `_recovery` shows how each copy recovered.
- **Disk-aware allocation (3.15.0 to 3.17.0):** OpenSearch's low, high and flood-stage disk watermarks. New copies
  stay off full disks, copies move off a disk past the high watermark, and an index on a disk past the flood stage
  gets `read_only_allow_delete` until there is room again.
- **Drain, explain and steer (3.18.0 to 3.21.0):** allocation filters (`require`, `include` and `exclude` by name,
  IP or node attribute) to empty a node before taking it out, awareness and forced awareness to spread copies over
  zones, `_cluster/allocation/explain`, and `_cluster/reroute` with `move`, `cancel` and the `allocate_*` commands.
- **Cluster state at scale (3.22.0 to 3.23.1):** a real cluster manager task queue behind `_cluster/pending_tasks`,
  and metadata published as diffs. A test holds a 100-node, 10,000-shard cluster state responsive.
- **Snapshots v2 (3.24.0 to 3.30.0):** incremental snapshots that write only what the repository lacks, `_cleanup`,
  `_status`, `_clone` and `_verify`, snapshots in the background with `wait_for_completion=false`, the global state
  (cluster settings, templates and ingest pipelines), and `s3`, `azure` and `gcs` repositories, signed with
  credentials from environment variables.
- **Snapshot policies (3.31.0 to 3.34.0):** snapshot management policies (`_plugins/_sm/policies`) take snapshots on
  a cron schedule and delete them by age and count, and ISM policies can take a snapshot of an index, for example
  before deleting it.
- **Mappings that tune themselves, and more of `query_string` (3.35.0 to 3.40.0):** Java date patterns in a date
  field's `format`, such as `yyyy/MM/dd HH:mm:ss Z`; `date_detection`, `dynamic_date_formats` and
  `numeric_detection`; dynamic templates by name, path or detected type, with `strict_allow_templates` and
  `false_allow_templates`; regular expressions (`/regex/` and the `regexp` query) and fuzzy terms (`term~2` and the
  `fuzzy` query); and a Prometheus metrics endpoint, `GET /_prometheus/metrics`. See [Mappings](../../guides/mappings/).
- **Audit logs (3.41.0):** failed logins, refused and granted requests and index changes, recorded as OpenSearch's
  security plugin records them, into a daily `security-auditlog-*` index, standard output or the server log, with
  `audit.yml` and the audit API. See [Users and roles](../../guides/users-and-roles/#audit-logs).
- **A change feed (3.42.0):** `GET /_edgewit/{index}/_changes` gives another system every document change and
  delete since a cursor, so it can keep a copy of an index. A follower that falls too far behind is told so with a
  410 instead of missing a delete. See [Following an index](../../guides/change-feed/).
- **Smaller on disk, faster `_bulk` (3.42.0 and 3.43.0):** compact generated `_id`s and a zstd document store, writes with a
  generated `_id` that skip the version lookup and the delete, and no per-document copies in `_bulk`. The comparison's
  data now takes 138 MiB against OpenSearch's 186 MiB and loads about 30% faster. See
  [Smaller on disk, faster `_bulk`](../../blog/smaller-on-disk-faster-bulk/).
- **Compliance audit of documents (3.44.0):** who read which watched fields and who wrote or deleted which documents,
  with the change as a JSON Patch, as OpenSearch's compliance audit logging records it. See
  [Compliance](../../guides/users-and-roles/#compliance-who-read-and-changed-which-documents).
- **Compliance audit of security and settings changes (3.45.0):** every change to users, roles, role mappings, action
  groups and the audit configuration, with password hashes hidden, and every cluster and index settings change with
  its old and new value. See
  [Security and settings changes](../../guides/users-and-roles/#security-and-settings-changes).
- **Audit log to another cluster or a webhook (3.45.0):** the `external_opensearch` and `webhook` destinations of
  OpenSearch's audit log, so the audit trail can live outside the cluster it watches, or reach Slack. See
  [Audit logs](../../guides/users-and-roles/#audit-logs).
- **Field masking (3.45.0):** a role's `masked_fields` shows sensitive values hashed (with the same salted hash as
  OpenSearch) or rewritten by regular expression, so a user can count and match records without reading the values.
  See [Field masking](../../guides/users-and-roles/#field-masking).
- **API keys (3.45.0):** OpenSearch 3.7's `_plugins/_security/api/apitokens`, so scripts and pipelines sign in with
  `Authorization: ApiKey` and a key's own scoped permissions instead of a user's password, and keys can be revoked
  at once. See [API keys](../../guides/users-and-roles/#api-keys).
- **Dashboards tenants (3.45.0):** `tenants.yml`, `_plugins/_security/api/tenants` and roles' `tenant_permissions`, so
  Dashboards' tenant selector lists the tenants each user may read or write, and each tenant, private ones included,
  keeps its own saved objects. See
  [Dashboards tenants](../../guides/users-and-roles/#dashboards-tenants).
- **Document- and field-level security in a cluster (3.45.0):** a restricted user's searches, counts, gets and `_mget`
  work on any node of a cluster; each node applies the user's `dls`, `fls` and `masked_fields` to its own shards, as
  OpenSearch does. See [Document- and field-level security](../../guides/users-and-roles/#document--and-field-level-security).
- **Edgewit 4.0: OpenSearch clients work without setup.** The first write creates its index. See
  [Edgewit 4.0](../../blog/edgewit-4/) and [Upgrading to 4.0](../upgrading-to-4/).
- **Faster nested buckets (vNEXT):** `terms` inside `terms`, `composite` and `multi_terms` are 3 to 9 times faster on a
  million documents, with the same answers. See [Benchmarks](../../reference/benchmarks/#nested-buckets).

## Next

- **Clustering at OpenSearch's level.** Clustering is being built out to match OpenSearch, in milestones that each
  ship on their own. Done so far: recovery after a reboot, disk-aware allocation, drain, explain and steer, cluster
  state at scale, snapshots v2, snapshot policies, cross-cluster search, cross-cluster replication with auto-follow and stats, and reads without refusals in a cluster (`_validate`, `_explain`, `collapse`, `top_hits`, `filters`, scroll, point in time and `slice`) and admin without refusals (custom `routing`, background tasks across the cluster, and security changes and API keys through the REST API on any node) (3.45.0), and segment replication (`index.replication.type: SEGMENT`) (3.46.0), cross-cluster `_count` and `_msearch` (3.47.0), and requests that wait for a cluster manager instead of failing (3.52.0). Still to come, in this order:
  - **Remote-backed storage:** segments and the write-ahead log kept in object storage, so a lost node's shards come
    back without a live copy.
  - **Searchable snapshots and search replicas:** indices searched straight from a snapshot repository, and search-only
    nodes.
  - **Traffic control:** adaptive replica selection, weighted routing, zone decommission and backpressure.

  Balancing by shard size, `total_shards_per_node`, `_cluster/stats` and `level=shards` in health also remain from the
  allocation milestones.
- **Beside clustering, in this order.** Safety and an easy start come first:
  1. **No acknowledged write is lost:** a write that a node acknowledged survives a failover in every case we can
     produce (under way, with the clustering work; replicas after a failover were fixed in 3.47.0).
  2. **No query can take a node down:** searches count the memory of their aggregations and hits and fail with
     OpenSearch's 429 `circuit_breaking_exception` before the node runs out, and `search.max_buckets` counts every
     returned bucket (done, 3.48.0); regular expressions are limited to `index.max_regex_length` characters (done,
     3.51.0); OpenSearch's mapping limits (fields, depth, nested objects) keep one document from filling a node with
     fields (done, 3.52.0); searches stop at their `timeout`, or `search.default_search_timeout`, with what they found,
     and as soon as their client leaves, on every node (done, 3.53.0); the clause limit holds for the whole query (done,
     3.54.0); document writes that would hold more than a tenth of a node's memory get OpenSearch's 429 (3.58.0), and
     so do searches past a queue of 1000 (4.1.0). Next: the same two limits on what the nodes of a cluster send each
     other.
  3. **Answers that differ from OpenSearch's:** `query_string` over every field no longer fails on a word a number
     cannot hold, and patterns score their best field (3.46.0); OpenSearch's limits on the clauses and terms of one
     query apply (3.47.0). `ignore_above`,
     `index: false` and `doc_values: false` work as in OpenSearch (done, 3.52.1).
  4. **OpenSearch clients work in the first hour:** the index settings that clients and log shippers send, such as
     `index.codec` and `index.translog.durability`, are accepted (done, 3.49.0). So are
     conditional writes, `if_seq_no` and `if_primary_term`, and `retry_on_conflict` (done, 3.50.0), and hidden
     indices, `index.hidden` with `expand_wildcards` (done, 3.56.0). The first write to an index creates it, as
     `action.auto_create_index` allows (done, 4.0.0).
  5. **Safe upgrades and a way in:** a test in CI [upgrades a loaded cluster](../../guides/upgrading-a-cluster/) node
     by node from the previous release, and others cut a node off, slow its disk, kill it during a bulk and set its
     clock wrong (done, 3.51.1). Next: `_reindex` from a remote OpenSearch.
  6. **Data streams:** create, write, search and rollover together.
  7. **Forward to a central OpenSearch:** an index's changes sent on to a real OpenSearch through `_bulk`, built on
     the change feed.
  8. **`nested` documents:** a `nested` query matches within one object, with `score_mode` and `inner_hits`, and the
     `nested` and `reverse_nested` aggregations count objects and their documents (done, vNEXT). Broad queries on large
     indexes are still slow, because the objects are read from `_source`.
  9. **Better text search:** analyzers for English and Finnish (done, 3.54.0), for Danish, Dutch, Hungarian, Irish,
     Norwegian, Romanian, Russian and Turkish (done, 3.57.0), for Armenian, Basque, Catalan, Estonian and Lithuanian
     (done, 3.58.0), for French, German, Italian, Portuguese, Spanish and Swedish (done, 4.0.0), and for Arabic,
     Bengali, Bulgarian, Czech, Hindi, Indonesian, Latvian, Persian and Sorani (done, 4.1.0) give OpenSearch's token
     for every word of long lists, and `fuzziness` on `match`, `multi_match` and the new `match_bool_prefix` finds
     misspelled words (done, 3.55.0). Next: the other languages and custom analyzers.
  10. **When you ask for it:** single sign-on, SQL and PPL in a cluster, and hard memory, image size and latency
      targets enforced in CI.
- **The rest of OpenSearch's security plugin,** one release each: the rest of the compliance audit (security
  changes, settings changes, webhook and remote sinks), field masking, API keys, document- and field-level security
  in a cluster and Dashboards tenants are done; `COMPLIANCE_EXTERNAL_CONFIG` follows.
- **The change feed, continued.** Cheap polls (an indexed `_seq_no`, so a read skips unchanged documents), long
  polling (a read that waits for the next change), and document- and field-level security applied to the feed (reads
  from any node of a cluster are done, 3.45.0).
- **`match` with `AND`.** The one search of the comparison where OpenSearch is still ahead, by about 5%.

## Later, if you need it

These are designed or sketched, and wait for users who need them:

- **WebAssembly plugins.** [Sidecar plugins](../../guides/plugins/) cover whole features; an embedded WebAssembly
  runtime would add custom per-document code (ingest processors, analyzers) without rebuilding anything.
