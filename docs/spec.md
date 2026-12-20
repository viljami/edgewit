# Edgewit — Product Specification (draft v0.6)

> Status: **draft**. Items marked **[Q#]** are open questions, listed at the end.
> This document is what every task definition is checked against. Changing it needs a human.

## 1. What Edgewit is

Edgewit is a single-node search and analytics engine built on [tantivy](https://github.com/quickwit-oss/tantivy). It speaks a **subset of the OpenSearch REST API**. Every endpoint it implements behaves as OpenSearch documents it, so existing OpenSearch clients and tools work unchanged for that subset.

It ships as:

1. **`edgewit-core`**, a Rust library: index lifecycle, durable writes, search, aggregations. No HTTP.
2. **`edgewit`**, the server binary: the OpenSearch-compatible HTTP API, configuration and security on top of `edgewit-core`.

It is built for private networks (VPC, LAN, edge devices such as the Raspberry Pi 4/5). It is **not** meant to be exposed to the public internet as is.

### OpenSearch is the source of truth

- For every implemented endpoint, the request format, response fields, status codes and error `type` values follow the [OpenSearch documentation](https://docs.opensearch.org/latest/api-reference/) of **one reference version**: `OPENSEARCH_VERSION` in `.github/workflows/ci.yml`, currently **3.10.1**.
- That reference version is used in three places, and CI keeps them equal:
  1. CI's oracle runs exactly that OpenSearch image.
  2. Task authors cite that version's documentation.
  3. `GET /` reports it as `version.number`, with `distribution: "opensearch"`.
- A compat test asserts that `GET /` reports `OPENSEARCH_VERSION`, against both the oracle and Edgewit. Bumping the reference version is a deliberate, human-made change: edit `ci.yml`, the oracle re-validates every compat test, and Edgewit's reported version must follow.
- Why the reported version matters: clients such as Grafana's OpenSearch data source detect the version and distribution from `GET /`, and choose how to build queries from them.
- An endpoint that is **not** implemented returns OpenSearch's error shape with status 400 or 405, and the type tells the client it is not supported. It never returns a silently different behavior.
- **Documented divergence (structured errors everywhere):** for an unknown route or a wrong method, real OpenSearch answers with a plain string (`{"error": "no handler found for uri [...] and method [...]"}`, or `{"error": "Incorrect HTTP method for uri [...] ...", "status": 405}`). Edgewit always answers with the structured shape from §5 and keeps OpenSearch's wording in `reason`. These cases are proven by Edgewit e2e tests, not compat tests.
- **Proof:** compat tests (`crates/edgewit-e2e/tests/compat`) run in CI against real OpenSearch **and** against Edgewit. A compat test that fails on real OpenSearch is a wrong test.

### Non-goals (v1)

- Replication on one node. Edgewit runs as one node (ADR 0019), where replicas are stored and reported unassigned as OpenSearch reports a replica no node can take, or as a cluster that spreads primaries and replicas over its data nodes (ADR 0022, ADR 0023).
- Multi-tenancy (OpenSearch Dashboards tenants), field masking, and external identity providers (LDAP, OIDC, SAML, JWT). Users, roles and index permissions are in (M19, ADR 0032), and so are document- and field-level security (ADR 0040).
- Scripts (Painless): no `script` processor, no `if` in ingest pipelines (ADR 0042).
- Plugins. They come after v1; see §9.
- Changing a mapping after an index is created, beyond what §4 allows.
- `nested` fields as separate hidden documents (a `nested` field is stored as an object, M12). `ip` and `geo_point` came in 2.11 (ADR 0035).

## 2. Hard constraints

| ID | Constraint | How CI proves it |
|----|-----------|------------------|
| C1 | The allocator must learn the page size at runtime, so one image runs on 4K, 16K (Raspberry Pi 5) and 64K-page kernels without adjustments. Edgewit uses mimalloc 3 (ADR 0029). No jemalloc in any form, and no other allocator that fixes the page size at build time (such as snmalloc): a 4K build crashes or misbehaves on 16K-page kernels. | `cargo deny check bans` (`deny.toml`) |
| C2 | Runs on `linux/amd64` and `linux/arm64` only. | Unit, integration and e2e tests run on native amd64 and arm64 runners against the image that is published |
| C3 | The image size is monitored. A PR that grows the image more than 10 % needs a size investigation (by the reviewer) and a human maintainer's approval label. There is no absolute budget yet; optimizing comes after the system works. | `image` job, `size-gate.sh`; size is reported in the summary of every CI run |
| C4 | Memory is measured and published, not yet limited (§8a). There is no hard target until the optimization milestone (M9). | e2e runs under `--memory 1g`; from M4, the memory benchmark runs on every `main` push |
| C5 | Every `.rs` file has 500 lines or fewer, tests included. One module per file. | `lint.sh` |
| C6 | Clippy pedantic is clean on all targets, tests included. There are no lint suppressions, and no `unsafe`. | `lint.sh` |
| C7 | Every endpoint that is implemented behaves as in OpenSearch. | `oracle` job plus e2e against the image |
| C8 | **Graceful shutdown.** On SIGTERM or SIGINT, Edgewit logs `shutting down`, stops accepting connections, closes idle connections, lets requests in flight finish for up to 5 s, commits every index with changes (D7), and exits with code 0. This also holds as PID 1 in the image, so `docker stop` returns at once. | Integration tests on `serve`; Edgewit e2e: `docker stop` and SIGINT on the image |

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
- **D6a.** Writes (index, create, update, delete, `_bulk`) accept `wait_for_active_shards` (`all`, a count, or `index-setting` for the default, 1) and wait up to `timeout` (default `1m`) for that many active copies of the shard, then fail with 503 `unavailable_shards_exception` (ADR 0024). A single node has one active copy.
- **D7.** On graceful shutdown (C8), after the last request ends, every index with changes is committed and its covered WAL segments are deleted, so the next start replays nothing. `kill -9` and power loss skip this; D2 still holds through the WAL.

**Proof:** a crash test streams writes, `kill -9`s the container at random points over N iterations, restarts it, and asserts that every acknowledged `_id` is present with its last acknowledged `_source`.

## 4. Data model (OpenSearch mappings subset)

- An index is defined by an OpenSearch [create index](https://docs.opensearch.org/latest/api-reference/index-apis/create-index/) body: `settings` and `mappings`. The **same JSON** is used by `PUT /{index}` and by index definition files (§6).
- Field types (v1): `keyword`, `long`, `integer`, `short`, `byte`, `double`, `float`, `boolean`, `date`, and `object` (flattened to dotted paths); `ip` (IPv4 and IPv6, stored as 32 hex digits of the IPv6 form so ranges and sorts follow address order) and `geo_point` (object, `[lon, lat]`, `"lat,lon"`, WKT `POINT` or geohash; ADR 0035). `text` comes with full-text search (milestone M8, ADR 0011), with the built-in analyzers `standard`, `simple`, `whitespace`, `keyword` and `stop`.
- `mappings.dynamic` supports:
  - `strict`: a document with an unmapped field is rejected with 400 `strict_dynamic_mapping_exception`.
  - `false`: unmapped fields are kept in `_source` but not indexed.
  - `true` (ADR 0026), **the default when `dynamic` is omitted, as in OpenSearch (ADR 0038, from 3.0)**: a document's unmapped fields are added to the mapping before it is written, with OpenSearch's default dynamic types: a whole number is `long`, a fraction `float`, `true`/`false` `boolean`, an object `object` (its fields mapped the same way), a string that parses as `strict_date_optional_time` and has a `-` a `date`, and any other string `text` with a `keyword` subfield that has `ignore_above: 256`. `null` and empty arrays map nothing; in an array the first non-null value decides. Once mapped, a value of another type gets OpenSearch's `mapper_parsing_exception`. `PUT`, `_create`, `_update` (`doc` and `upsert`), `_bulk` and `_reindex` all map this way. In a cluster the new fields are mapped on the cluster manager, and every node has them before the document is written. **Documented divergences:** as for every `ignore_above` (below), the `keyword` subfield keeps long strings whole; `numeric_detection`, `date_detection: false`, custom `dynamic_date_formats` and dynamic templates are not supported.
- Indices created before 3.0 keep the `dynamic` they were created with (`strict` when the client omitted it, the 2.x default). Set `"dynamic": "strict"` on an index or template to catch a typo in a field name rather than map it.
- New fields may be added to the mapping of an existing index (`PUT /{index}/_mapping`). Changing the type of an existing field returns OpenSearch's `illegal_argument_exception`.
- `_source` is always stored. `_update` needs it.
- `_id`: given by the client, or generated (OpenSearch-style random id) when the client gives none.
- `_version` and `_seq_no` / `_primary_term` are returned as in OpenSearch: `_version` counts per document, and `_seq_no` is a counter per shard, as in OpenSearch (one counter per index for a one-shard index).
- Index names follow OpenSearch's rules: lowercase; none of `\ / * ? " < > | , # :` or spaces; must not start with `-`, `_` or `+`; must not be `.` or `..`; at most 255 bytes.
- **Supported create-index body (everything else is rejected, never ignored).** Edgewit accepts a small subset and answers the rest with OpenSearch's own 400 error, so nothing is silently dropped:
  - Top-level keys: `settings`, `mappings`, `aliases` (below); any other key returns OpenSearch's `parse_exception` ("unknown key [x] for create index").
  - Settings, in the `index.`-prefixed, nested or plain form: `number_of_shards` (`1` to `1024`, fixed at creation), `number_of_replicas` (any whole number from `0`, stored and reported; one node cannot assign a replica, so an index that asks for one is `yellow`, as on a one-node OpenSearch), `refresh_interval` (stored; it takes effect with documents, M3), `auto_expand_replicas` (`false`, `N-M` or `N-all`; on one node the replicas are set to the lower bound, as OpenSearch does; M12), `unassigned.node_left.delayed_timeout` (a time value, default `1m`: how long a cluster waits for a node that left before copying its replicas elsewhere, ADR 0051). Any other setting returns OpenSearch's `settings_exception` ("unknown setting [index.x] …").
  - **Documented addition (data retention, ADR 0012):** `data.retention` (a whole number of days, `1` to `3650`, as in Amazon OpenSearch Serverless) and `timestamp_field` (default `@timestamp`; must be a `date` field in the mappings when retention is set, a dotted path for an object's field). A document whose timestamp values are all older than the retention is deleted within `retention.check_interval_secs` (§6). Open-source OpenSearch refuses both settings, so no client written for it sends them.
  - **Shards (ADR 0019):** each shard has its own WAL, `_seq_no` and tantivy index under the index's directory. A document goes to the shard OpenSearch's routing puts it on (murmur3 of the `_id`, `index.number_of_routing_shards` derived as OpenSearch derives it), so `_cat/shards` and `preference=_shards:…` show the same split as OpenSearch. A search runs on every shard and reduces hits, totals and aggregations exactly. **Documented divergence:** a custom `routing` parameter is refused as an unknown parameter; the `_id` always routes.
  - Mappings: `dynamic` at the root and on any object (an object inherits its parent's); `_meta` at the root (kept and shown, as OpenSearch Dashboards' migrations read it); `properties`; per field `type`, `properties` (objects) and `format` (dates only). Objects also take `enabled: false` (the object is kept in `_source` and nothing in it is mapped or indexed). Leaf fields take `index`, `doc_values`, `store` and `norms` (booleans) and `ignore_above` (keyword), which are kept and shown (M12). The `nested` type is accepted and stored as an `object` (below). `format` accepts the built-in names `strict_date_optional_time`, `date_optional_time`, `strict_date_time`, `epoch_millis` and `epoch_second`, joined with `||`; custom patterns are rejected with 400. Any other field parameter returns OpenSearch's `mapper_parsing_exception` ("unknown parameter [x] on mapper [f] of type [t]").
  - **Documented divergences (M12, OpenSearch Dashboards' saved-objects index):** a `nested` field is an `object`, so a `nested` query matches clauses on different objects of the same document; `index: false`, `doc_values: false`, `store` and `norms` change nothing (the field is still indexed and searchable; OpenSearch refuses a search on a field with neither index nor doc values), and `ignore_above` does not skip long values.
- `GET /{index}` and `GET /{index}/_mapping` show `"dynamic"` only when the index was given it (at creation, by a template or by `PUT /{index}/_mapping`), as OpenSearch does; an index from before 3.0 always shows it.
- **Index settings after creation** (OpenSearch's `GET`/`PUT /{index}/_settings`): `GET` shows each index's settings as `GET /{index}` does. `PUT` takes settings in the same forms as the create body, optionally wrapped in `settings`; `number_of_replicas`, `refresh_interval`, `data.retention` and `unassigned.node_left.delayed_timeout` may change, and `null` resets a setting to its default. `number_of_shards` and `timestamp_field` are fixed at creation (OpenSearch's "Can't update non dynamic settings …" 400). An empty body is `parse_exception`; a body without settings is `action_request_validation_exception` ("no settings to update"). A change applies to every resolved index in one catalog commit, or to none.
- **Multi-target index paths** follow OpenSearch: `{index}` in `GET`, `HEAD` and `DELETE /{index}`, `GET`/`PUT /{index}/_mapping`, `GET`/`PUT /{index}/_settings` and `GET /_cat/indices/{index}` takes a comma list, `*` wildcards and `_all`. A missing concrete name returns 404 `index_not_found_exception` (and nothing is changed); a wildcard that matches nothing is not an error. Wildcard and `_all` deletes are allowed, as with OpenSearch's default `action.destructive_requires_name: false`.
- **Aliases (ADR 0014):** an alias names one or more indices, with an optional `filter` (a query) and `is_write_index`. Aliases come from the create body's `aliases`, `POST /_aliases` (`add`, `remove`, `remove_index`, applied in one catalog commit or not at all) and `PUT|POST|DELETE /{index}/_alias/{name}`. Every multi-target `{index}` above, `_search`, `_count` and `_refresh` resolve an alias to its indices; a search through a filtered alias sees only what its filter matches. Writes go to the alias's write index, or its only index; single-document reads need an alias with one index. Names, collisions with index names, two write indices and `DELETE /{alias}` answer with the 3.10.1 oracle's errors. **Documented divergence:** alias routing and `is_hidden` are refused with 400.
- **Index templates (T-149):** composable templates (`PUT|POST|GET|HEAD|DELETE /_index_template/{name}`, `GET /_index_template`) with `index_patterns`, `template` (`settings`, `mappings`, `aliases`), `priority`, `version` and `_meta`. When an index is created through the API, the matching template with the highest priority gives it settings, mappings and aliases; the create body's own win (settings key by key, mappings merged field by field, aliases joined). Two templates with the same priority and overlapping patterns, `?create=true` on an existing name, missing templates, bad names and patterns answer with the oracle's errors. Templates live in `<data_dir>/templates.json`, replaced atomically. Component templates (`PUT|POST|GET|HEAD|DELETE /_component_template/{name}`, `GET /_component_template`, ADR 0035) hold `template` and `version`/`_meta`; an index template's `composed_of` merges them in order before its own `template`. **Documented divergences:** data streams are not supported; a template's `template` must be a create body Edgewit accepts; `_simulate_index` is not implemented. Templates do not create indices: writing to a missing index is still 404 (Q13).
- **Rollover (ADR 0015):** `POST /{alias}/_rollover[/{new_index}]` with optional `conditions` (`max_age`, `max_docs`, `max_size`, `max_primary_shard_size`) and the new index's `settings`, `mappings` and `aliases`. When there are no conditions or one is met, a new index (named after the old one's trailing number plus one, unless given) is created with the matching template and becomes the alias's write index, in one catalog commit. `dry_run` only checks. Answers and errors follow the 3.10.1 oracle. **Documented divergence:** size conditions measure the index's bytes on disk.
- **Close and open (ADR 0035):** `POST /{index}/_close` and `/_open` take index expressions. A closed index keeps its data and metadata; reads and writes answer `index_closed_exception`, wildcards leave it out, `_cat/indices` shows it as `close`, and `_cluster/state` shows OpenSearch's block `4`.
- **Index metadata is durable like documents (D2):** an acknowledged create, delete or mapping change survives `kill -9` and power loss, and an interrupted one never leaves a partly created index behind.

## 5. API (OpenSearch subset, v1)

| Method & path | OpenSearch API |
|---|---|
| `GET /` | Cluster info (name, `version.number` = `OPENSEARCH_VERSION`, tagline). Clients probe this. |
| `GET /_cluster/health` | Cluster health (`green`; `yellow` while an index asks for replicas; `red` while recovering or, in a cluster, while a primary is unassigned; in a cluster `yellow` while a replica is unassigned or being copied). `wait_for_status` and `wait_for_no_relocating_shards` wait up to `timeout`, then answer 408 with `timed_out` |
| `GET\|PUT /_cluster/settings` | Cluster settings (below) |
| `POST\|DELETE /_cluster/voting_config_exclusions` | In a cluster: take cluster-manager-eligible nodes out of the voting configuration (`node_names` or `node_ids`), and clear the exclusions, removing excluded nodes that left (`wait_for_removal`, default `true`) (ADR 0023). 400 on a single node |
| `GET /_nodes[/{node_id}][/{metric}]` | Nodes info for the node, or the live members of its cluster (below) |
| `GET /_nodes[/{node_id}]/stats[/{metric}[/{index_metric}]]` | Nodes stats for the one node (below) |
| `GET /_cat/health` · `GET /_cat/nodes` · `GET /_cat/shards[/{index}]` · `GET /_cat/count[/{index}]` · `GET /_cat/aliases[/{alias}]` | `_cat` APIs, as text or `?format=json`, with `v` and `h` |
| `GET\|POST [/{index}]/_mget` | Multi-get (below) |
| `PUT /{index}` · `DELETE /{index}` · `GET /{index}` · `HEAD /{index}` | Create, delete, get and check an index |
| `PUT /{index}/_mapping` · `GET [/{index}]/_mapping` | Put mapping (add fields only), get mapping |
| `GET /_resolve/index/{name}` | The indices and aliases a comma list of names and `*` patterns names (OpenSearch Dashboards' index pattern wizard); a name that matches nothing is left out |
| `GET /_cat/master` · `/_cat/cluster_manager` · `/_cat/pending_tasks` · `/_cat/thread_pool` · `/_cat/allocation` · `/_cat/repositories` · `/_cat/snapshots/{repository}` · `/_cat/segments[/{index}]` · `/_cat/recovery[/{index}]` | More `_cat` APIs (ADR 0035): the node's own state in OpenSearch's columns; no tasks are pending and thread pools are empty |
| `GET /_cluster/state[/{metric}[/{index}]]` | Cluster state: `cluster_name`, `version`, `state_uuid`, `master_node`, `cluster_manager_node`, `blocks`, `nodes`, `metadata` (indices, templates), `routing_table`, `routing_nodes`, filtered by metric and index (ADR 0035) |
| `GET /_cluster/health/{index}` · `level=indices` | Health of some indices, and per index; a missing index is `red` and waits for `timeout`, then 408. `level=shards` is refused with 400 |
| `GET /_recovery` · `GET /{index}/_recovery` · `active_only` · `detailed` | How each shard copy recovered (ADR 0053): `EMPTY_STORE` for a primary of an index created since its node started, `EXISTING_STORE` for one opened from its own files, `PEER` for a replica its primary copied whole (`INDEX`, bytes under `index.size`) or caught up (`TRANSLOG`, operations under `translog`); `DONE` once the copy is in sync. `active_only` leaves out the finished ones. A missing index is a 404 |
| `POST [/{index}]/_flush` · `POST [/{index}]/_forcemerge` · `POST [/{index}]/_cache/clear` | Flush (a refresh, which commits), force merge to `max_num_segments`, clear cache (nothing to clear) |
| `POST /{index}/_close` · `POST /{index}/_open` | Close and open (§4) |
| `PUT\|POST\|GET\|HEAD\|DELETE /_component_template/{name}` · `GET /_component_template` | Component templates (§4) |
| `GET /_cat/templates[/{name}]` · `GET /_cat/plugins` | Composable templates as a `_cat` table; plugins (none) |
| `GET /_template` | Legacy templates: always `{}` (Edgewit keeps only composable templates) |
| `GET /_cat/indices` | List indices (`?format=json` supported) |
| `PUT\|POST /{index}/_doc/{id}` | Index a document (create or replace) |
| `POST /{index}/_doc` | Index with a generated `_id` |
| `PUT\|POST /{index}/_create/{id}` | Create only; 409 `version_conflict_engine_exception` if it exists |
| `GET /{index}/_doc/{id}` · `HEAD /{index}/_doc/{id}` | Get a document; check it exists |
| `DELETE /{index}/_doc/{id}` | Delete a document |
| `POST /{index}/_update/{id}` | **Partial update**: `doc` (merged into `_source`), `upsert`, `doc_as_upsert`, `detect_noop`. 404 `document_missing_exception` if the document is missing and there is no upsert. `script` returns 400. |
| `POST /{index}/_delete_by_query` | Delete the documents a query matches (below) |
| `POST /{index}/_update_by_query` | Write the documents a query matches again with their current source (below) |
| `POST /_reindex` | Copy the documents a query matches into another index (below) |
| `PUT\|POST\|GET\|DELETE /_snapshot/{repository}` · `GET /_snapshot` | `fs` snapshot repositories (below, ADR 0025) |
| `PUT\|POST\|GET\|DELETE /_snapshot/{repository}/{snapshot}` | Take, list and remove snapshots (below) |
| `POST /_snapshot/{repository}/{snapshot}/_restore` | Restore a snapshot's indices (below) |
| `POST /_bulk` · `POST /{index}/_bulk` | NDJSON with `index`, `create`, `update` and `delete` actions; per-item results |
| `GET\|POST [/{index}]/_search` | Search (below) |
| `GET\|POST [/{index}]/_count` | Count |
| `GET\|POST\|DELETE /_search/scroll[/{scroll_id}]` · `?scroll=` on `_search` | Scroll (below, ADR 0034) |
| `POST /{index}/_search/point_in_time` · `GET\|DELETE /_search/point_in_time/_all` · `DELETE /_search/point_in_time` · `pit` in a `/_search` body | Point in time (below, ADR 0034) |
| `POST /{index}/_refresh` | Refresh |
| `PUT\|GET\|DELETE /_ingest/pipeline/{id}` · `GET /_ingest/pipeline` · `GET\|POST /_ingest/pipeline[/{id}]/_simulate` · `GET /_ingest/processor/grok` · `pipeline` on writes, `_bulk` and `_reindex` | Ingest pipelines (below, ADRs 0042, 0043) |
| `GET\|POST [/{index}]/_analyze` | The tokens of a text (below, ADR 0044) |
| `GET\|POST [/{index}]/_validate/query` | Whether a query is valid, and how Lucene shows it (below, ADR 0045) |
| `GET\|POST /{index}/_explain/{id}` | Whether a document matches, and how its score is computed (below, ADR 0045) |
| `GET\|POST /_plugins/_sql` | A SQL `SELECT`, `SHOW TABLES` or `DESCRIBE`, run as searches (below, ADR 0046, ADR 0047) |
| `POST /_plugins/_sql/close` | Frees a SQL cursor (ADR 0049) |
| `POST /_plugins/_ppl` | A PPL query, run as searches and then on the rows (below, ADR 0048) |
| `GET\|POST [/{index}]/_msearch` | Multi-search (below) |
| `GET [/{index}]/_stats[/{metric}]` | Index statistics (below) |
| `PUT\|POST\|GET\|HEAD\|DELETE /_index_template/{name}` · `GET /_index_template` | Index templates (§4) |
| `POST /{alias}/_rollover[/{new_index}]` | Rollover (§4) |
| `POST\|GET /_aliases` · `PUT\|POST\|DELETE /{index}/_alias/{name}` · `GET /_alias[/{name}]` · `GET /{index}/_alias[/{name}]` · `HEAD /_alias/{name}` | Aliases (§4) |
| `PUT\|GET\|DELETE /_plugins/_rollup/jobs/{id}` · `GET /_plugins/_rollup/jobs` | Create, get, delete and list index rollup jobs (below) |
| `POST /_plugins/_rollup/jobs/{id}/_start\|_stop` · `GET /_plugins/_rollup/jobs/{ids}/_explain` | Start, stop and explain rollup jobs |
| `PUT\|GET\|DELETE /_plugins/_ism/policies/{id}` · `GET /_plugins/_ism/policies` | Create, replace, get, delete and list ISM policies (below) |
| `POST /_plugins/_ism/add/{index}\|remove/{index}` · `GET /_plugins/_ism/explain[/{index}]` | Put indices under a policy, take them out, explain where they are |

**Delete by query (T-148):** the body's `query` (required) and `max_docs` are read like a `_search` body; each match is deleted as one document delete, so it is in the WAL and acknowledged like `DELETE /{index}/_doc/{id}` (D1). It sees what the last refresh made searchable, as in OpenSearch; `?refresh=true` refreshes afterwards. `{index}` may name aliases, whose filters apply. `conflicts=proceed` counts documents already gone as `version_conflicts`; otherwise the first one stops the request with 409. `slices`, `scroll_size` and `requests_per_second` are accepted and change nothing.

**Tasks (ADR 0041):** `_reindex`, `_delete_by_query` and `_update_by_query` each run as a task. With `wait_for_completion=false` they answer `{"task": "<node id>:<number>"}` at once; `GET /_tasks/{task_id}` answers `completed`, the task (its counters in `status`) and, once done, its `response` or `error`, waiting up to `timeout` with `wait_for_completion=true`. `GET /_tasks` lists running tasks (`actions`, `nodes`, `detailed`, `group_by`); `POST /_tasks[/{task_id}]/_cancel` stops them before their next batch, and their answer says `"canceled": "by user request"`. **Documented divergences:** results are kept in memory (the last 1000), not in a `.tasks` index, so a restart forgets them; only these three requests are tasks; in a cluster each node keeps its own tasks and `wait_for_completion=false` is refused with 400.

**Analyze (ADR 0044):** `_analyze` answers the tokens of `text` (a string or a list) with OpenSearch's offsets (UTF-16), types and positions: by `analyzer` (the built-ins), by a `field`'s index analyzer, the index's `default`, or a `tokenizer` (`standard`, `whitespace`, `letter`, `lowercase`, `keyword`, with `max_token_length`) with `filter`s (`lowercase`, `uppercase`, `stop` with `stopwords` and `ignore_case`); `explain` shows each stage. **Documented divergences:** OpenSearch's other analyzers, tokenizers and filters, char filters and normalizers are refused with a 400.

**Validate and explain (ADR 0045):** `_validate/query` answers `valid` and, with `explain`, each index's query as Lucene's `Query.toString` shows it (`all_shards` per shard); a query that does not parse or build answers `valid: false` with its error. `_explain` answers `matched` and the score's explanation: Lucene's BM25 tree for text queries, `bool` sums and constant scores. **Documented divergences:** error strings without OpenSearch's nested causes, `rewrite` shown as without it, some queries shown by name, short descriptions of non-text clauses inside a `bool`, and both refused in a cluster.

**SQL (ADR 0046):** `_plugins/_sql` runs a `SELECT` of fields or `*` from an index expression, with `WHERE` (comparisons, `IN`, `BETWEEN`, `LIKE`, `IS NULL`, `AND`, `OR`, `NOT`), `ORDER BY`, `LIMIT` and `OFFSET`, as a search, and answers as the SQL plugin does in `jdbc`, `csv` or `raw`, with its column types, column order and errors. **Aggregates (ADR 0047):** `count`, `count(DISTINCT)`, `sum`, `avg`, `min` and `max`, with `GROUP BY` and `HAVING`, run as a `composite` aggregation; `SHOW TABLES LIKE` and `DESCRIBE TABLES LIKE ... [COLUMNS LIKE ...]` list indices and fields (and need `indices:admin/mappings/get`). It needs `cluster:admin/opensearch/ql/sql/query` and `indices:data/read/search` on the index; document- and field-level security apply. **Documented divergences:** at most 10 000 rows; parser errors may name another token. **Cursors (ADR 0049):** `fetch_size` pages a `SELECT` without `GROUP BY` or `OFFSET` behind a `cursor`, read from a scroll owned by the caller, and `_plugins/_sql/close` frees it. **Functions (ADR 0050):** a column may be an expression of fields, arithmetic and string, number and condition functions, named as written, with the plugin's types and errors. Not yet: expressions in `WHERE`, `GROUP BY` and `ORDER BY`, date functions, and SQL in a cluster.

**PPL (ADR 0048):** `_plugins/_ppl` runs `source=<index> [condition]` with `where`, `fields`, `sort`, `head`, `rename` and `stats ... by`, pushing the leading conditions and a `stats`, or a `sort` and `head`, down to the search and running the rest on the rows, and answers as the plugin does with PPL's types. It needs `cluster:admin/opensearch/ppl` and `indices:data/read/search` on the index; document- and field-level security apply. **Documented divergences:** errors without the plugin's `code`, `context` and `suggestion`; `=` on a `text` field without a `keyword` multi-field matches a word. **Functions (ADR 0050):** `eval` computes fields with the same expressions, typed as PPL types them; `dedup`, `top` and `rare` reduce the rows as the plugin does. Not yet: the other commands, date functions, and PPL in a cluster.

**Ingest pipelines (ADR 0042):** pipelines are stored with `PUT /_ingest/pipeline/{id}` (kept in `<data_dir>/ingest_pipelines.json`), parsed and refused as OpenSearch does, and run over a write named by `?pipeline=`, a `_bulk` action's `pipeline`, or the index settings `index.default_pipeline` (`_none` for none) and `index.final_pipeline`; a pipeline that moves a document to another index runs that index's final pipeline, and a final pipeline may not move one. `drop` answers a `noop` item; `_bulk` reports `ingest_took`. `_simulate` runs a stored or inline pipeline, with `verbose`. Processors: `set`, `append`, `remove`, `remove_by_pattern`, `rename`, `copy`, `dot_expander`, `lowercase`, `uppercase`, `trim`, `urldecode`, `convert`, `bytes`, `split`, `join`, `sort`, `gsub`, `json`, `date`, `drop`, `fail`, `pipeline` and `foreach`, and (ADR 0043) `grok`, `dissect`, `kv`, `csv`, `html_strip`, `date_index_name`, `fingerprint` and `community_id`, with `ignore_missing`, `ignore_failure`, `on_failure`, `tag` and Mustache templates. `GET /_ingest/processor/grok` lists the 312 built-in grok patterns. Date math in an `_index` a pipeline sets (`date_index_name`) is resolved before the final pipeline is chosen. `_reindex` runs `dest.pipeline` and the destination's default and final pipelines; a dropped copy counts as `updated`. **Documented divergences:** `script`, `if` and every other processor are refused with 400; in a cluster a pipeline may not change `_index` or `_id` (400), so `date_index_name` does not run there; a write that `date_index_name` sends to a missing index is a 404, since no index is created on write; a `_routing` a pipeline sets is ignored; Mustache sections are refused; grok runs on `fancy-regex`, so rare Oniguruma syntax may match differently, and `html_strip` may differ from Lucene on broken markup; `GET /_ingest/processor/grok` always sorts.

**Index State Management (T-151, ADR 0016):** policies are parsed, refused and rendered as the 3.10.1 index-management plugin does, kept in `ism.json` with the same `_seq_no`/`_version` bookkeeping (`if_seq_no` replaces one). `add`, `remove` and `explain` take index expressions; a policy's `ism_template` puts each index created after it (by `PUT /{index}` or a rollover) under the matching policy with the highest priority. Every `ism.job_interval_secs` (§6) each managed index takes one step: initialize, run the state's next action, check its transitions in order, enter the chosen state. Actions: `rollover` (of the index's `plugins.index_state_management.rollover_alias`, an index setting Edgewit stores, with `min_size`, `min_primary_shard_size`, `min_doc_count`, `min_index_age`) and `delete`. Transition conditions: `min_index_age`, `min_doc_count`, `min_size`, `min_rollover_age`. A failed action is retried on the next runs up to its `retry.count`. **Documented divergences:** the other actions and the `cron` condition are refused with 400; the managed index keeps the policy it was initialized with until it is removed and added again (no change-policy API); `explain` messages beyond the ones the 3.10.1 oracle shows are Edgewit's.

**Node and cluster APIs (ADR 0019):** `GET /`, `_cluster/health`, `_nodes` and the `_cat` APIs report the node's identity: `cluster.name` and `node.name` from the config (§6), and a `cluster_uuid` and node id generated on the first start and kept in `<data_dir>/node.json`. `_nodes` answers `settings`, `http` and `plugins` (none); the other metrics describe a JVM Edgewit does not have and are left out, and an unknown metric is ignored, as in OpenSearch. `_nodes/stats` reports `indices` (the `_stats` counters summed over every shard: `docs`, `store`, `indexing`, `search`, `refresh`), `os` (memory, swap, CPU percent and load average), `process` (open and maximum file descriptors, CPU, virtual memory) and `fs` (the file system holding `data_dir`), read from Linux's `/proc`; the other metrics (`jvm`, `thread_pool`, `transport`, ...) are accepted and left out. Unknown metrics and index metrics, `_all` with other metrics, and index metrics without `indices` get OpenSearch's 400 `illegal_argument_exception`s. `_cluster/settings` accepts a set of cluster settings tools commonly set (`cluster.routing.allocation.*`, `cluster.routing.rebalance.enable`, `cluster.max_shards_per_node`, `cluster.blocks.*`, `action.auto_create_index`, `action.destructive_requires_name`, `search.max_buckets`, `search.default_search_timeout`, `indices.recovery.max_bytes_per_sec`), checks their values, keeps persistent ones in `<data_dir>/cluster_settings.json` and transient ones until the server stops, and shows them with `flat_settings` and `include_defaults`; any other setting gets OpenSearch's `settings_exception` ("persistent setting [x], not recognized"). **Documented divergences:** the accepted cluster settings are kept and shown but change nothing on one node; `_cat/nodes` reports `-` for the JVM and OS gauges; `_cat` text tables left-align every column.

**Multi-get:** `docs` entries (`_index`, `_id`, `_source`) or, with `{index}`, an `ids` list; `_source`, `_source_includes` and `_source_excludes` in the URL set the default filter. Each document is read in real time, like `GET /{index}/_doc/{id}`, and answers found, `found: false`, or the error that kept it from being read (a missing index), while the others are still answered. **Documented divergence:** `routing`, `stored_fields` and `version` in a document entry are refused with 400.

**Scroll and point in time (ADR 0034):** `?scroll=` on `_search` opens a scroll over the shards as they are at that moment and answers the first page with `_scroll_id`; `/_search/scroll` (the id and `scroll` in the body or the URL) answers the next page, echoing the id when `scroll` renews the keep-alive; `DELETE /_search/scroll` frees the ids given, or `_all`, answering `num_freed` in shards. `POST /{index}/_search/point_in_time?keep_alive=` opens a point in time; a `/_search` whose body has `pit: {id, keep_alive}` searches it with any sort and `search_after`, and answers with `pit_id`. Both see neither writes nor deletes made after they opened. Keep-alives are at most a day; at most 500 scrolls and 300 points in time are open; refusals (`from` or `search_after` or `size: 0` in a scroll, `pit` on an index path, a missing or malformed id, an expired context) are OpenSearch's. **Documented divergences:** not in a cluster (400); contexts do not survive a restart; `slice` is refused like any unknown key.

**Multi-search (T-152):** the body is newline-delimited header and `_search` body pairs and must end with a newline. A header's `index` (a name, an expression or an array) defaults to `{index}`, or every index; its other OpenSearch keys are accepted and change nothing, and an unknown key refuses the request. Each search answers like `_search` plus its `status`, or with its error and status; a body that does not parse refuses the whole request, as in OpenSearch.

**Index statistics (T-154):** `_stats` answers in OpenSearch's shape (`_shards`, `_all`, `indices.<name>.{uuid, primaries, total}`) with the metrics `docs` (searchable and deleted documents), `store` (bytes on disk), `indexing`, `search` and `refresh`. The counters count since the index was opened by this process, as OpenSearch's count since its node started; `total` equals `primaries` (no replicas are assigned). **Documented divergences:** the other OpenSearch metrics (`merge`, `segments`, `translog`, ...) are accepted and left out; the times not measured are 0.

**Update by query and reindex (ADR 0025):** `_update_by_query` takes `_delete_by_query`'s parameters and body (a body is optional: no body updates every document) and writes each match again with its current source, so a field mapped after the documents were written becomes searchable; the answer counts `updated`. `_reindex` reads `source.index` (a name, an expression or a list), `source.query`, `source.size` (the batch size), `dest.index`, `dest.op_type` (`index` or `create`), `max_docs` and `conflicts`, and copies each match with its `_id` and current source; the answer counts `created`, `updated` and `version_conflicts`. A missing destination is created with its matching template and the mappings of the first source index (**documented divergence:** OpenSearch maps the destination from the copied documents instead). Both refuse `script` (400: there is no scripting language); `_reindex` refuses `source.remote` and a destination it reads from (400 `action_request_validation_exception`). In a cluster each data node works on its own primaries and the counts are summed; `_reindex` creates the destination through the manager first.

**Snapshots (ADR 0025):** `path.repo` (§6) lists the directories repositories may live in; `PUT /_snapshot/{repository}` registers an `fs` repository whose `settings.location` (absolute, or relative to the first `path.repo`) is inside one of them, else 500 `repository_exception`; another type is a 500 too. A snapshot (`PUT /_snapshot/{repository}/{snapshot}`, body `indices`, `ignore_unavailable`, `include_global_state`) copies each shard's documents and each index's settings, mappings and aliases into the repository; the answer is the snapshot with `wait_for_completion=true`, else `{"accepted": true}`, and either way the snapshot is complete when the answer comes. A taken name is 400 `invalid_snapshot_name_exception`; `GET` lists snapshots (names, `*`, `_all`), `DELETE` removes them, a missing one is 404 `snapshot_missing_exception`. `_restore` (`indices`, `ignore_unavailable`, `rename_pattern` and `rename_replacement` as a regular expression, `include_aliases`, `index_settings`, `ignore_index_settings`) creates each index again and writes its documents back; an index that exists refuses the whole restore with 500 `snapshot_restore_exception`. In a cluster the repository must be a directory every node sees at the same path (a shared file system, as OpenSearch requires): every data node writes its own primaries, and restore creates the indices through the manager. **Documented divergences:** a restored document's `_version` and `_seq_no` start again at 1 and 0; the global state (templates, cluster settings, ISM and rollups) is not in a snapshot; snapshots are not incremental (each one copies every document); there is no `_status`, `_clone`, `_verify` or `_cleanup`, and no other repository type.

**About partial updates:** OpenSearch has no `PATCH` method. Partial updates go through `POST /{index}/_update/{id}`, so Edgewit does the same.

**Missing index:** writing to an index that does not exist never creates it. The response is 404 `index_not_found_exception`; in `_bulk`, it is a per-item 404. This is OpenSearch's behavior with `action.auto_create_index: false`.

**Search: structured data first, text later.** Numbers, dates, ranges, exact matches and aggregations come first.

- **v1 queries** (numeric, date, boolean and keyword fields): `match_all`, `term` (equal), `terms`, `range` (`gt`, `gte`, `lt`, `lte`; date math like `now-7d` and `format`), `exists`, `ids`, and `bool` (`must`, `should`, `must_not`, `filter`). On `ip` fields `term` also takes a CIDR block; on `geo_point` fields `geo_bounding_box` (`top_left`/`bottom_right`, `top_right`/`bottom_left` or `top`/`left`/`bottom`/`right`, wrapping across the antimeridian) and `geo_distance` (`distance` with units) match, while `term`, `terms`, `range` and a plain sort answer OpenSearch's errors (ADR 0035).
- **v1 paging and sorting:** `from`/`size`, `sort` (by field, `_doc` or `_score`), `_source` filtering, `track_total_hits`, `search_after`.
- **Shards (ADR 0019):** `preference=_shards:0,2` searches and counts only those shards (the other `preference` values pick among a shard's copies in a cluster, ADR 0024; an unknown `_` value is a 400); `search_type=dfs_query_then_fetch` scores with term statistics of every searched shard, so scores do not depend on how documents split across shards. `query_then_fetch` (the default) scores per shard, as OpenSearch does.
- **Field collapsing (T-153, ADR 0017):** `collapse` on a `keyword` or numeric field, with `inner_hits` (`name`, `from`, `size`, `sort`, `_source`): one hit per value, the best by the request's sort, with the value in `fields`; `hits.total` counts every match. Paging and sorting apply to the groups. **Documented divergence:** `collapse` with `search_after` is refused with 400 (OpenSearch allows it when the sort is on the collapse field).
- **Documented divergences (ADR 0008):** a body that is not JSON gets `json_parse_exception` with Edgewit's own message, not the JVM parser's; filtered `_source` keys come out sorted; a shard failure's `failed_shards[].node` is `edgewit`.
- **v1 aggregations:** tantivy implements an Elasticsearch-compatible aggregation format. Pass the request through to it and adjust the response only where the oracle tests show differences. (M6 found the adjustments larger than computing the aggregations directly, so Edgewit has its own collectors on the indexed fields: ADR 0009.)
  - Bucket: `histogram`, `date_histogram` (with `fixed_interval`, `calendar_interval` or the legacy `interval`), `range`, `date_range` (date math, `format`, `time_zone`), `terms`, `filters` (M11, ADR 0027: named or anonymous queries, `other_bucket`, `other_bucket_key`), and `composite` (ADR 0035: `terms`, `histogram` and `date_histogram` sources with `order`, `size` and `after`; `after_key`; at the top level only; `missing_bucket` is accepted and documents without a value are left out), and `multi_terms` (2.12: two or more `terms` sources with `missing`, `size`, `min_doc_count` and `order` by `_count`, `_key` or a sub-aggregation; `key` as an array and `key_as_string` joined with `|`; at the top level only, like `composite`, which it runs as).
  - Metric: `avg`, `min`, `max`, `sum`, `stats`, `extended_stats` (M11: `sigma`), `value_count`, `percentiles` (`percents` as numbers or numeric strings), `cardinality`, and `top_hits` (T-153, ADR 0017: `from`, `size` (default 3), `sort`, `_source`; under `terms`, `histogram`, `date_histogram`, `range`, or at the top).
  - Pipeline (M11, ADR 0027): `derivative` (with `unit`), `cumulative_sum`, `moving_avg` (models `simple`, `linear`, `ewma`), `moving_fn` and `bucket_script`, with `buckets_path` to a metric, a pipeline before them or `_count`, and `gap_policy` (`skip`, `insert_zeros`). Only `bucket_script` may sit under any bucket aggregation; the others need a `histogram` or `date_histogram` parent, as in OpenSearch. **Documented divergence:** there is no Painless. A `moving_fn` or `bucket_script` script may use numbers, `params.<name>`, `+ - * / %`, parentheses and `MovingFunctions.{max, min, sum, unweightedAvg, linearWeightedAvg, stdDev, ewma}` on `values`, every number a double; any other script, the `holt` models, `minimize`, `predict` and `format` are refused with a 400 that says they are not supported by Edgewit.
  - Sub-aggregations (nesting).
  - **Documented divergences (ADR 0009):** `terms` counts are exact across several indices or shards, so `doc_count_error_upper_bound` is always 0.
  - **`cardinality` (ADR 0020):** `precision_threshold` as in OpenSearch (default 3000): exact up to OpenSearch's switch point (3072 distinct values by default), estimated past it from a sketch of OpenSearch's size. The estimate is within OpenSearch's error but not its exact number.
- **Post-v1 (M8):** full text — the `text` type, analyzers, `match`, `match_phrase`, `multi_match`, `prefix`, `wildcard`, scored as OpenSearch scores them (ADR 0011). **Documented divergence:** Edgewit has no fuzzy matching (`fuzziness`), no custom or language analyzers, no `multi_match` types `cross_fields`, `phrase_prefix` and `bool_prefix`, and no scoring `rewrite` for `prefix` and `wildcard`; each is refused with a 400 that says it is not supported by Edgewit.
- **Grafana (M11, ADR 0027):** everything Grafana's OpenSearch data source sends is accepted, for dashboards, Explore and alerting. `_field_caps` (`GET` and `POST`, with or without `{index}`) lists the fields whose full dotted names match `fields` (a comma list with `*` wildcards; required, else 400 `illegal_argument_exception`): per field and type, `searchable` and `aggregatable` (`text` is not aggregatable), the objects above a listed field as `object`, OpenSearch's metadata fields (`_id`, `_index`, `_source`, …), the `indices` of each type when a field has several, and with `include_unmapped` an `unmapped` type for the indices without it; `ignore_unavailable` skips missing names. A request body (`index_filter`) is refused with a 400. `GET /{index}/_settings/{name}` returns only the settings whose full names match `name` (a comma list with `*`), leaving out an index with none; `flat_settings` shows them flat on both settings routes. A search's `fields` and `docvalue_fields` (names or `*` patterns, or `{"field", "format"}`) add each hit's mapped values under `fields`, after `_source`: values from `_source` as the mappings index them, multi-fields included, a date in the requested `format` or its own; `docvalue_fields` sorts each field's values (a keyword's without duplicates) and refuses a `text` field as OpenSearch does. **Documented divergences:** a `format` on a field that is not a date is refused with a 400; `fields` does not show unmapped fields (`include_unmapped`). Not in M11: the data source's PPL queries (`_plugins/_ppl`), and its `geohash_grid` and `nested` bucket types, which need field types Edgewit does not have.
- **OpenSearch Dashboards (M12–M14, ADR 0028):** Dashboards 3.10 starts on Edgewit, migrates its saved-objects index there, and runs Discover, the standard visualizations, TSVB, Timeline and dashboards. What it needs beyond the APIs above:
  - Search body: `highlight` (`pre_tags`, `post_tags`, `fields` as an object or an array of patterns, `fragment_size`, `number_of_fragments`, `require_field_match`, `encoder: html`; OpenSearch's other options are accepted), `version`, `seq_no_primary_term`, `stored_fields` (`_none_` leaves out `_id` and `_source`; any other list keeps `_source` only when it is asked for), and an empty `script_fields`.
  - Queries: `simple_query_string` (its syntax rewritten to `query_string`), `match_phrase_prefix` (the last term expanded to at most `max_expansions` indexed terms), `constant_score`, and `nested` (its query run on the whole document, §4).
  - URL parameters of `_search`: `_source`, `_source_includes`, `_source_excludes`, `rest_total_hits_as_int`, `track_total_hits`, `ignore_unavailable`, `allow_no_indices`, `expand_wildcards`; `timeout` and `ignore_throttled` are accepted and change nothing. `_update` takes `_source`, `_source_includes` and `_source_excludes` and answers with the document under `get`.
  - `filter_path` on every route: names with `*` and `**`, and `-` to exclude, as OpenSearch filters a response.
  - Aggregations: `time_zone` on `date_histogram` (an offset or an IANA name), `meta` shown on each aggregation's result, and `_value` in a `bucket_script` with one `buckets_path`.
  - **Documented divergences:** highlighting marks whole words of `_source` values, as the default `unified` highlighter does for the standard analyzer, but cuts fragments at word boundaries rather than sentences; a non-empty `script_fields` is refused with a 400 (there is no Painless). Not supported: `_plugins/_query` (SQL, PPL) and the security plugin's APIs, which Dashboards does not need without those plugins.
- **`query_string` (M10, ADR 0026):** Lucene's classic syntax: terms, `"phrases"` with `~slop`, `field:` and `field:(groups)`, `+`, `-`, `AND`, `OR`, `NOT`, `&&`, `||`, `!`, `^boosts`, `*` and `?` wildcards, inclusive and exclusive ranges with `*` for an open end, `>`, `>=`, `<`, `<=`, `_exists_:field`, `\` escapes. Parameters: `query`, `default_field` or `fields` (with `^boosts` and `*` patterns; every field when neither is given), `default_operator`, `analyzer`, `lenient`, `allow_leading_wildcard`, `minimum_should_match`, `tie_breaker`, `phrase_slop`, `boost`; OpenSearch's other parameters are accepted and change nothing. A string that does not parse is OpenSearch's 400 `query_shard_exception` ("Failed to parse query [..]"). The `q` URL parameter of `_search` and `_count` is a `query_string` query that replaces the body's query, with `df`, `default_operator`, `analyzer`, `analyze_wildcard` and `lenient`. **Documented divergence:** regular expressions (`/re/`) and fuzzy terms (`term~`) are refused with a 400 saying they are not supported by Edgewit; Edgewit's scores for a `query_string` may differ from OpenSearch's where Lucene rewrites the query differently, but the same documents match.

**Index rollups (OpenSearch's index-management plugin, ADR 0013).** A rollup job summarises a source index into a target index: one document per bucket of its dimensions (exactly one `date_histogram` with a `fixed_interval` or `calendar_interval`, then any `terms` and `histogram`), holding the bucket's document count and its metrics (`min`, `max`, `sum`, `avg`, `value_count`). Bodies, rendering, validation messages and 404 `status_exception`s follow the 3.10.1 oracle. Edgewit runs due jobs itself, once a second at most. A job that is not `continuous` rolls everything up once and is then disabled; a continuous one rolls up each bucket once it ended `delay` ago. Jobs and their state survive `kill -9`. The target index is created with `plugins.rollup_index: "true"` and, as an Edgewit addition (ADR 0018, #146), `timestamp_field: "<date field>.date_histogram"`, so `index.data.retention` set on it later expires summaries by their bucket start. As in OpenSearch, the target maps that field as a plain `date`: a `range` on the rollup index reads numbers as epoch milliseconds whatever the source field's `format`, so a client sends the `format` with the range. A search on it must have `size: 0`, may filter on dimensions (`match_all`, `bool`, `range`, `term`, `terms`, `exists`) and aggregate with `terms`, `date_histogram` (a multiple of the job's interval), `histogram`, `min`, `max`, `sum`, `avg` and `value_count` on what the job kept; it answers as the same search on the source index would.
  - **Documented divergences (ADR 0013):** rolled-up metrics are `double` (OpenSearch: `float`); an existing job cannot be updated (409); only `interval` schedules, UTC, and calendar intervals up to a week; a failed run disables the job; searching rollup and plain indices together fails the whole search; the target mapping has no `_meta.rollups`.

**HTTP:**

- One port (9200) serves HTTP/1.1 and **h2c** (HTTP/2 cleartext with prior knowledge), with keep-alive.
- `_bulk` request bodies are streamed with backpressure, so a large bulk never sits fully in memory. **Documented divergence:** a bulk that fails after its first batch (1000 operations or 4 MiB) keeps the batches written before the failure; OpenSearch refuses all of it (ADR 0007).
- Errors use OpenSearch's shape: `{"error": {"root_cause": [...], "type": "...", "reason": "..."}, "status": N}`. **Documented divergence:** Edgewit leaves out `caused_by`, which OpenSearch fills with its JVM JSON parser's own messages (ADR 0006).

**Edgewit-only endpoints.** Paths under `/_edgewit/` can never be index names (they start with `_`), so they cannot collide with OpenSearch routes.

| Method & path | What it is |
|---|---|
| `GET /_edgewit/openapi.json` | OpenAPI 3.1 document, generated at build time from the route definitions, so it lists exactly the endpoints that exist. |
| `GET /_edgewit/docs` | Interactive API reference rendered from that document. Its JS and CSS are bundled into the binary, so it works without internet access. |

With security on (the default), these endpoints need credentials like every other endpoint.

**Cluster mode (ADR 0022, ADR 0023, ADR 0024):** with `discovery.type: zen` nodes form a cluster. They find each other through `discovery.seed_hosts`; the nodes named in `cluster.initial_cluster_manager_nodes` bootstrap a new cluster once all of them are found, and elect a cluster manager (Raft) among the cluster-manager-eligible nodes, which a majority of them must reach. The cluster state (members, live members, index metadata and templates, cluster settings, ISM and rollup state, voting exclusions, where each primary and replica is) is replicated to every node. Every node answers the whole API: metadata changes (ISM and rollup APIs included) run on the elected manager, which answers once every live node has applied them; document requests run on the node of the document's primary; `_bulk` and `_mget` split by node; `_search`, `_count`, `_msearch` and `_cat/count` read one copy of each shard, primary or in-sync replica, taking each in turn or as `preference` asks (ADR 0024), and reduce as one node does; `_refresh`, `_delete_by_query`, `_update_by_query`, `_reindex` and `_stats` run on every data node (counts summed); `_nodes/stats` asks each selected node. Each shard copy is allocated to the live data node holding the fewest copies, never two copies of a shard on one node; once every copy is in sync, a node holding two or more copies more than another moves one to it (a replica first, one move at a time, a moved primary handed over with a new primary term), so a node that joins later is filled (ADR 0024). A primary writes each batch to every replica before it acknowledges, as OpenSearch does; `_shards.successful` counts the copies that applied it, `wait_for_active_shards` waits up to `timeout` for that many active copies (then 503 `unavailable_shards_exception`), and `?refresh` refreshes the replicas too; a replica that misses a write is marked stale through the manager first, and a new or stale replica is brought up to date by its primary. A replica whose node leaves stays allocated to it, unassigned and counted in `delayed_unassigned_shards`, for the index's `index.unassigned.node_left.delayed_timeout` (default `1m`), and is caught up if the node returns in time; after that it is allocated to another node (ADR 0051). A replica that is not in sync is caught up with only the documents and deletes it missed when its primary term is the shard's and the primary still keeps those deletes (the last 10,000), else copied whole (ADR 0052). `_recovery` reports each copy's last recovery, gathered from every data node (ADR 0053). Allocation is disk-aware (ADR 0054): every `cluster.info.update.interval` (default `30s`) the manager measures each data node's disk under `data_dir`; a node past `cluster.routing.allocation.disk.watermark.low` (default `85%`) gets no new replica and no moved copy, and one past `watermark.high` (default `90%`) not even a new primary. Watermarks are shares used (`85%`, `0.85`) or bytes that must stay free (`50gb`), all of one kind and rising from low to flood stage, as OpenSearch checks them; `cluster.routing.allocation.disk.threshold_enabled: false` turns them off, and with one data node they do not apply. When a primary's node is gone, an in-sync replica takes over (the primary term grows) and the cluster stays `green` or `yellow`; without one the primary is unassigned, the cluster is `red`, searches report the shard in `_shards.failed` and writes to it answer 503 `unavailable_shards_exception`. The manager runs ISM and rollup jobs over the whole cluster. `_cluster/health`, `_cat/health`, `_cat/nodes`, `_cat/shards`, `_cat/indices`, `_nodes` and `GET /` describe the cluster. Nodes talk over HTTP on `transport.port`, or HTTPS with mutual TLS when `transport.tls.*` is set; the transport carries no user credentials, so a cluster with security on needs `transport.tls.*` (mutual TLS). **Not in a cluster yet:** `index_definitions_dir` (refused at startup), searches with `collapse`, `top_hits` or `filters` whose shards are on more than one node (400). **Documented divergences:** `_primary_term` in write answers is 1; copies are balanced by count only (no shard size or awareness), and of the `cluster.routing.*` settings only the disk watermarks apply; a node past the high watermark keeps its copies, and the flood stage blocks nothing yet; no adaptive replica selection; `_stats` `total` equals `primaries`; `dfs_query_then_fetch` sums term statistics per node.

## 6. Configuration

- One TOML file, passed with `--config <path>` or `EDGEWIT_CONFIG`. Precedence: defaults < file < `EDGEWIT_*` environment variables.
- Keys and defaults:

  | Key | Default |
  |---|---|
  | `bind` | `0.0.0.0:9200` |
  | `data_dir` | **required**, no default |
  | `index_definitions_dir` | unset: no definition files |
  | `writer_memory_mb` (per index) | `50`; minimum `15` (tantivy's minimum) |
  | `limits.max_body_bytes` | `104857600` (100 MB, OpenSearch's `http.max_content_length` default) |
  | `limits.max_concurrent_streams` | `100` (HTTP/2 requests in flight per connection) |
  | `limits.max_connections` | `1024` (open connections per listener; more wait in the backlog) |
  | `log.level` | `info`; one of `error`, `warn`, `info`, `debug`, `trace` |
  | `tls.cert_file`, `tls.key_file` | unset: plain HTTP. Both set: HTTPS only, from a PEM certificate chain and its private key (ADR 0021) |
  | `retention.check_interval_secs` | `3600`; minimum `1`. How often indices with `index.data.retention` are swept (ADR 0012) |
  | `ism.job_interval_secs` | `300`; minimum `1`. How often each index an ISM policy manages takes its next step (ADR 0016; OpenSearch's `job_interval` is 5 minutes) |
  | `cluster.name` | `edgewit`; non-empty, no `:` |
  | `node.name` | `edgewit` |
  | `node.roles` | `["cluster_manager", "data", "ingest", "remote_cluster_client"]`; with `single-node` discovery it must hold `data` and `cluster_manager` (or `master`); in a cluster any roles, `[]` for a coordinating-only node |
  | `node.attr.<name>` | none; free-form attributes reported by `_nodes` |
  | `discovery.type` | `zen` when `discovery.seed_hosts` or `cluster.initial_cluster_manager_nodes` is set, else `single-node`; one of the two |
  | `discovery.seed_hosts` | empty; `host` or `host:port` (port `9300`) of nodes of the cluster. With `zen`, required unless the node is one of `cluster.initial_cluster_manager_nodes` |
  | `cluster.initial_cluster_manager_nodes` | empty; the `node.name`s of the cluster-manager-eligible nodes that bootstrap a new cluster (ADR 0022) |
  | `transport.port` | `9300`; the port other nodes of a cluster reach this one on |
  | `transport.host` | unset: the host of `bind`; the address the transport listens on |
  | `transport.publish_host` | unset: the address this machine reaches the first seed host from; the host other nodes connect to |
  | `path.repo` | empty: no snapshot repository can be registered; the directories `fs` repositories may live in (ADR 0025). The same paths on every node of a cluster |
  | `security.enabled` | `true` (from 3.0, as in OpenSearch; ADR 0038). Users, roles and role mappings as OpenSearch's security plugin has them (ADR 0032) |
  | `security.source` | `api`: the configuration lives in `data_dir/_security` and the security REST API changes it, seeded from `security.config_dir` on the first start. `files`: the YAML files in `security.config_dir` are read at every start and the REST API only reads. A cluster needs `files` and `transport.tls.*` |
  | `security.config_dir` | unset; a directory with `internal_users.yml`, `roles.yml`, `roles_mapping.yml` and `action_groups.yml` in OpenSearch's format. Required with `source = "files"` |
  | `security.password_min_length` | unset; the shortest password the REST API accepts (`plugins.security.restapi.password_min_length`) |
  | `security.password_strength` | `strong`; one of `fair`, `good`, `strong`, `very_strong` (`plugins.security.restapi.password_score_based_validation_strength`) |
  | `security.restapi_roles_enabled` | `["all_access", "security_rest_api_access"]`; the roles that may use the security REST API (`plugins.security.restapi.roles_enabled`) |
  | `transport.tls.cert_file`, `transport.tls.key_file`, `transport.tls.ca_file` | unset; all three or none. PEM certificate chain, its key, and the authorities whose certificates the transport accepts: mutual TLS between nodes (ADR 0023) |
  | `plugins.sidecars` | empty; `<name>=http://<host>:<port>` per sidecar plugin, such as `_alerting=http://alerting:9300` (comma-separated in `EDGEWIT_PLUGINS__SIDECARS`). Requests to `/_plugins/<name>` and under it go to that sidecar (ADR 0051) |
  | `plugins.timeout_secs` | `60`; minimum `1`. How long a sidecar plugin has to start its answer before Edgewit answers 504 |

- Environment variables: `EDGEWIT_` + the key in upper case, with `__` for each nesting level (`EDGEWIT_BIND`, `EDGEWIT_LOG__LEVEL`, `EDGEWIT_LIMITS__MAX_BODY_BYTES`). `EDGEWIT_CONFIG` and `EDGEWIT_INITIAL_ADMIN_PASSWORD` are also recognized.
- **OpenSearch's names (ADR 0019):** the variables the OpenSearch Docker image reads set the cluster keys too, so an OpenSearch `docker-compose.yml` runs unchanged: `cluster.name`, `node.name`, `node.roles` (comma list), `node.attr.<name>`, `discovery.type`, `discovery.seed_hosts`, `cluster.initial_cluster_manager_nodes` and its old name `cluster.initial_master_nodes`, `transport.port`, `transport.host`, `transport.publish_host` and `path.repo` (comma list), and the security switches (ADR 0038): `DISABLE_SECURITY_PLUGIN=true` sets `security.enabled = false`, `plugins.security.disabled` sets the opposite of `security.enabled`, and `OPENSEARCH_INITIAL_ADMIN_PASSWORD` is read when `EDGEWIT_INITIAL_ADMIN_PASSWORD` is not set. `EDGEWIT_*` variables win over them. The image's entrypoint runs under bash, which passes on variables whose names are not shell identifiers. Settings that cannot run stop startup with an error that names the key: seed hosts or initial cluster managers with `discovery.type: single-node`, a single node without the `data` or `cluster_manager` role, `zen` without seed hosts on a node that does not bootstrap, an unknown `discovery.type`, and `index_definitions_dir` in a cluster.
- **Removed in 3.0 (ADR 0038):** the 2.x token. An `[auth]` table in the file, `EDGEWIT_AUTH_TOKEN` or any `EDGEWIT_AUTH__*` variable stops startup with an error that names it and points to Upgrading to 3.0.
- **Fail fast.** Startup exits with code 1 and an error that names the offending key, variable, value or path when:
  - the config file has a key that is not listed above;
  - an `EDGEWIT_*` environment variable is not recognized;
  - a value has the wrong type or is invalid (for example `bind = "nope"`, `writer_memory_mb = 10`, `log.level = "loud"`);
  - a required key (`data_dir`) is set by neither the file nor the environment;
  - the config file given by `--config` or `EDGEWIT_CONFIG` cannot be read or parsed.
- Keys with a default may be omitted. Setting a key to its default value is allowed.
- **Security (ADR 0032, on by default from 3.0):** Edgewit checks users and permissions as OpenSearch's security plugin does. `DISABLE_SECURITY_PLUGIN=true` (or `security.enabled = false`) turns it off; on a non-loopback bind address the server then logs a startup warning. With security on there and no `tls.*`, it warns that passwords cross the network unencrypted.
  - Every endpoint except `/_plugins/_security/health` needs HTTP Basic credentials of an internal user, `GET /` (`cluster:monitor/main`) and `GET /_cluster/health` (`cluster:monitor/health`) included, as in OpenSearch. A missing or wrong one returns 401 with `WWW-Authenticate: Basic realm="OpenSearch Security"`, and a wrong one is logged at `warn` with the user name and client address, never the password.
  - Passwords are stored as bcrypt hashes. `EDGEWIT_INITIAL_ADMIN_PASSWORD` creates the user `admin`, mapped to `all_access` through the backend role `admin`, when there is no user yet; it must pass the password policy. Without any user, startup stops.
  - A user's roles come from `roles_mapping` (by user, backend role or client address) and from its own `opendistro_security_roles`. Each endpoint needs the permission OpenSearch's endpoint needs (`indices:data/read/search`, `cluster:monitor/health`, …), with OpenSearch's action groups and built-in roles. A missing one returns 403 `security_exception`, `no permissions for [<actions>] and User [name=<user>, backend_roles=[…], requestedTenant=null]`. An endpoint without a known permission needs every cluster permission.
  - `_bulk`, `_mget` and `_msearch` check each item, and a refused item gets its own 403 in the answer while the others run; `_reindex` and `_aliases` check every index they name.
  - The security REST API under `/_plugins/_security/` (`authinfo`, `api/account`, `api/permissionsinfo`, and `api/internalusers`, `api/roles`, `api/rolesmapping`, `api/actiongroups` with GET, PUT, PATCH and DELETE) answers as OpenSearch's does. Hashes are never shown.
  - A scroll belongs to the user who opened it, as in OpenSearch's security plugin: another user's `/_search/scroll` gets 403 `security_exception` "Wrong user in reader context", and freeing another user's scroll frees nothing (ADR 0039). A `pit` search runs on `/_search`, so it needs `indices:data/read/search` on every index (**documented divergence:** OpenSearch checks the point in time's own indices).
  - **Document- and field-level security (ADR 0040):** a role's `dls` query (with `${user.name}`, `${user.roles}` and `${attr.internal.<name>}`) limits the documents and its `fls` (`field`, or `~field` to hide) the fields of the indices its patterns match, as in OpenSearch: the queries of all matching grants are joined with OR, a field is shown when any rule shows it, and a grant without them lifts nothing. Searches, `_msearch`, `_count`, `_cat/count`, scrolls, gets, `_mget` and `_field_caps` apply them; a hidden field is unmapped for queries, sorts and aggregations and absent from `_source` and highlights. For a restricted index, `_update` and `_bulk` updates get OpenSearch's 403 "Update is not supported when FLS or DLS or Fieldmasking is activated"; `_delete_by_query`, `_update_by_query`, point in time, `_reindex` and searches in a cluster get a 403 `security_exception` that they are not supported yet.
  - Refused rather than ignored: `masked_fields` in a role, a `dls` that is not a JSON object, an `fls` that mixes shown and hidden fields, and any key OpenSearch does not have.
- **Sidecar plugins (ADR 0051):** each entry of `plugins.sidecars` owns `/_plugins/<name>` and everything under it. Edgewit signs the caller in and checks the cluster permission `cluster:admin/edgewit/plugins/<name>/read` (GET, HEAD) or `…/write` (any other method), then forwards the request as it came (method, path, query, headers, streamed body) without `Authorization` and `Cookie`, adding `X-Edgewit-User` and `X-Edgewit-Roles` (comma-separated) when security is on, and streams the sidecar's answer back. A sidecar that cannot be reached answers 502 `plugin_unavailable_exception`; one that has not started its answer within `plugins.timeout_secs` answers 504 `timeout_exception` (**documented divergence:** OpenSearch's plugins run in the node, so it has no such answers). A name must be `_` and then lowercase letters, digits, `_` or `-`; the names Edgewit serves itself (`_security`, `_sql`, `_ppl`, `_ism`, `_rollup`), a name listed twice, HTTPS, credentials in the URL and a URL with a path or query stop startup with an error that never echoes the URL.
- **TLS (ADR 0021):** with `tls.cert_file` and `tls.key_file` the listener speaks only HTTPS (TLS 1.2 and 1.3, rustls's defaults; ALPN `h2` and `http/1.1`). One without the other, an unreadable file, a file without a certificate or a key that does not fit it stops startup. The files are read at startup; a renewed certificate takes a restart.
- **Index definition files:**
  - Each `{name}.json` in `index_definitions_dir` holds an OpenSearch create-index body. The index is created at startup if it is missing.
  - If the existing mapping differs in a way the mapping rules don't allow, startup fails with a clear error. Fields that were added are applied.
  - `DELETE` on an index defined by a file returns 400.

## 7. Code and test rules

- A Cargo workspace with three crates: `crates/edgewit-core`, `crates/edgewit` and `crates/edgewit-e2e` (tests only). Small test-only helper crates `crates/edgewit-testkit-*` hold test code shared by more than one crate; shipped crates use them from `[dev-dependencies]` only (CLAUDE.md, PR #93).
- One module per file, 500 lines or fewer. Unit tests go in a sibling `<module>/tests.rs`, declared with `#[cfg(test)] mod tests;`.
- Test layers:

  | Layer | Where | Runs against |
  |---|---|---|
  | Unit | `<module>/tests.rs` | one module |
  | Integration | `crates/*/tests/` | library API, in-process server |
  | Compat e2e | `crates/edgewit-e2e/tests/compat` | real OpenSearch (oracle) **and** the Edgewit image, amd64 + arm64 |
  | Edgewit e2e | `crates/edgewit-e2e/tests/edgewit` | the Edgewit image: durability, security, config |
  | Crash | in Edgewit e2e | the §3 proof |
  | Mutation | `cargo mutants --in-diff` | changed code (reviewer step) |

- Prefer the simplest design that passes the acceptance tests. Before writing something new, reuse tantivy features (aggregations, query parsing).

## 8. Delivery

- Images go to `ghcr.io/viljami/edgewit` for `linux/amd64` and `linux/arm64`. Each architecture is built and tested natively, then combined into one multi-arch tag.
- Tags:
  - `main`, `latest`, the Cargo version and `sha-…` on `main`;
  - semver on `v*` tags.
- Nothing is published unless every gate passed.

## 8a. Memory benchmark

From M4 (when bulk ingestion exists), a benchmark documents memory use:

- **Method:**
  - Start the release image with a fresh data directory.
  - Create one index with a fixed mapping (keyword, numeric and date fields).
  - `_bulk`-insert a deterministic synthetic dataset in steps up to N documents (default 1M).
  - After each step, record the container's RSS (from the cgroup) and the on-disk size.
  - Also record idle RSS after the last commit.
- **Output:**
  - `bench/memory.csv` with columns `docs`, `rss_bytes`, `disk_bytes` and `arch`.
  - A chart of memory used against documents inserted, for amd64 and arm64. It is rendered as a Mermaid `xychart` in the CI job summary and in `docs/benchmarks.md`, which GitHub renders.
- **Gate:** none for now. The numbers are for humans to track, like image size (C3). Limits come in M9.

## 9. Milestones

The product owner and lead dev cut tasks from these milestones, in this order. Each milestone ends with every gate green on both architectures.

| M | Scope | Proof of done |
|---|---|---|
| M1 | Server skeleton: config file and environment variables, `GET /` (reports `OPENSEARCH_VERSION`), `GET /_cluster/health`, HTTP/1.1 + h2c, OpenSearch error shape, `/_edgewit/openapi.json` and `/_edgewit/docs`; graceful shutdown (C8) | Compat tests green on the oracle and on both images; Edgewit e2e and integration tests green |
| M2 | Index lifecycle: create, delete, get and check an index; `_mapping`; `_cat/indices`; explicit mappings (§4); index name rules; persists across restarts | Compat + restart e2e |
| M3 | Documents: `_doc`, `_create`, get, delete, `_update` (`doc`, `upsert`, `doc_as_upsert`); WAL + recovery (§3); refresh semantics; 404 on a missing index | Compat + **crash test** (§3) |
| M4 | `_bulk`: streamed NDJSON, per-item results, backpressure; memory benchmark and chart (§8a) | Compat + large-bulk e2e; benchmark chart in every `main` CI summary |
| M5 | Search: structured queries, paging, sorting, `_count` | Compat |
| M6 | Aggregations (§5 list) | Compat |
| M7 | Auth (Bearer + Basic; replaced by M19 users in 3.0) and index definition files | Edgewit e2e |
| **v1** | **M1–M7** | All gates; images published as `latest` from `main` |
| M8 | Full-text: the `text` type, analyzers, `match` family | Compat |
| M9 | **Optimization** (postponed until after M15 and M16): memory, image size and performance. Set hard targets from the benchmark data (Q3, Q10), then make them CI gates | Benchmarks meet the targets; targets enforced in CI |
| M10 | `query_string` | Compat |
| M11 | Grafana's OpenSearch data source: dashboards, Explore and alerting over Edgewit, every request it sends accepted | Grafana e2e against a real Grafana |
| M12 | OpenSearch Dashboards starts on Edgewit: its `.kibana` saved-objects index, its migrations and the mapping options and APIs they need | Dashboards e2e: starts, saves and loads objects |
| M13 | OpenSearch Dashboards Discover: its search with highlighting, filters and the surrounding-documents view | Dashboards e2e: Discover lists and filters documents |
| M14 | OpenSearch Dashboards visualizations, TSVB, Timeline and dashboards: the aggregations and options they send | Dashboards e2e: the visualizations' searches and a Timeline expression answer |
| M15 | **Benchmark against Quickwit and OpenSearch**: the same data, ingest and queries; memory, image size, throughput and latency | Published comparison, rerunnable in CI |
| M16 | **Allocator investigation** (done, ADR 0029): the system allocator against platform-agnostic alternatives under tokio load, on amd64 and on arm64 with 16K and 64K pages. jemalloc and other build-time page-size allocators are excluded. Result: mimalloc 3, about twice the `_bulk` throughput of glibc with less memory | ADR with measurements (`bench/compare/results/2026-12-18-allocators.md`); an allocator is adopted only if it clearly wins |
| M17 | **Sidecar ingestion**: a documented `_bulk` contract for producers (batch size, ordering, retries, idempotent `_id`s, how per-item errors and backpressure are reported), and first-party sidecars that stream from NATS JetStream and from Apache Iggy into `_bulk`, acknowledging a message only after Edgewit acknowledged its document | The contract published on the site; e2e per sidecar against a real NATS JetStream and Iggy: every message arrives once, also across a sidecar or Edgewit restart |
| M18 | **Test-strength audit**: review every test for softness (assertions weakened to pass, `contains` where the whole answer is known, snapshots that hide the asserted value, cases that skip, oracle-recorded expectations replaced by Edgewit's output) and for gaps against this spec, then harden or add tests | An audit report listing each finding and its fix; every finding closed or turned into an issue |
| M19 | **Users and roles** (ADR 0032): OpenSearch's security plugin model of internal users, roles, role mappings and action groups behind `security.enabled`; permission checks on every endpoint and on each item of `_bulk`, `_mget`, `_msearch`, `_reindex` and `_aliases`; the security REST API | Integration tests of every check; Edgewit e2e on the image |

Rule: **make it work first.** No optimization work before M9 (which follows M15 and M16, so targets come from the comparison), unless a gate fails or a human asks for it. "Simplest correct" beats "fast".

## 10. Later (each needs its own spec section)

- Plugin system. Sidecar plugins are in (ADR 0051). Per-document extension points (ingest processors, scripts, analyzers/tokenizers) would use an embedded WebAssembly runtime; that mechanism gets its own ADR when a task needs it.
- Component templates, a Prometheus metrics endpoint (node metrics are in `_nodes/stats`).
- **Review (v2):** the bundled JS/CSS of `GET /_edgewit/docs` grows the image. Remove it, or replace it with a link to hosted API docs.

## Answered

- **Q1:** arm64 only, no armv7.
- **Q2:** no absolute size budget yet. Size is monitored, and growth over 10 % needs a human (C3).
- **Q5:** partial updates through `POST /{index}/_update/{id}`, because OpenSearch has no `PATCH`.
- **Q6:** numbers, dates, ranges, equality and aggregations come first (M5–M6). Text search follows in M8, after v1, and `query_string` comes last (M10).
- **Q7:** OpenSearch compatibility is required for every endpoint that is implemented.
- **Q8:** both Bearer and Basic auth are accepted. *Superseded in 3.0 (ADR 0038):* the token is gone; internal users sign in with HTTP Basic, as in OpenSearch.
- **Q11:** mappings are explicit by default. The default is `strict`; `dynamic: true` maps new fields as OpenSearch does (§4, ADR 0026). *Superseded in 3.0 (ADR 0038):* the default is `true`, as in OpenSearch.
- **Q12:** `GET /` reports the reference OpenSearch version, `OPENSEARCH_VERSION` (3.10.1), which is also the version the oracle runs and the version whose docs we follow.
- **Q14:** graceful shutdown commits every index before exit, so the next start replays nothing (§3 D7, C8, ADR 0006).
- **Q13:** writing to a missing index returns 404 `index_not_found_exception`. Indices are never created automatically.

- **Q3:** no hard memory target yet. Memory against documents is benchmarked and charted from M4 (§8a); targets are set in M9.
- **Q4:** `ip`, `nested` and `geo_point` are not in v1. (`ip` and `geo_point` came in 2.11, ADR 0035.)
- **Q9:** indices from definition files cannot be deleted through the API; it returns 400.
- **Q10:** performance targets are set in M9, after M8, from benchmark data.

## Open questions


Add new ones here as **[Q#]**.
