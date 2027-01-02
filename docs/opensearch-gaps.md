# What Edgewit still lacks from OpenSearch

OpenSearch 3.10's REST API, mappings, queries and plugins against Edgewit 25.0. Which requests of OpenSearch's official
specification Edgewit answers is measured at every build of the site: `site/src/generated/parity.json`, shown on the
[compatibility page](https://viljami.github.io/edgewit/reference/compatibility/#api-parity), lists each missing one. `docs/spec.md` stays the definition of
what Edgewit does; this page lists what it does not, so the next milestones can be chosen from it. Each gap answers with an
OpenSearch error (400, 403, 404 or 405) rather than a different behavior, as spec §1 requires. Exceptions are in "Accepted
without effect".

The groups below are ordered by how often edge workloads (log shippers, Grafana, OpenSearch Dashboards, scripts written
for OpenSearch) hit them. Each proposed milestone delivers something usable on its own.

## 1. Reading large results

Done: scroll and point in time (ADR 0034), in a cluster too (ADR 0094, ADR 0095), and `slice` (ADR 0096).

## 2. Ingest pipelines

Done in 3.3.0, milestone 1 (ADR 0042): the pipeline API, `_simulate`, `?pipeline=` on writes and `_bulk`,
`index.default_pipeline` and `index.final_pipeline`, and 23 processors that need no scripting. `script` and `if` were
refused then. Done in 3.4.0, milestone 2 (ADR 0043): `grok` and `_ingest/processor/grok`, `dissect`, `kv`, `csv`,
`html_strip`, `date_index_name`, `fingerprint`, `community_id` and `dest.pipeline` in `_reindex`. Done in 7.13.0
(ADR 0153, ADR 0154): `user_agent` and `geoip`. Done in 7.13.0 (ADR 0157): pipelines that move a
document in a cluster. Edgewit's own since 9.0.0 (ADR 0184): `split_document`.
Done in 22.6.0 (ADR 0297): `hierarchical_routing`, `acl_routing`, `temporal_routing`, with their search processors, and
`split_to_fields`. Done in 22.8.0 (ADR 0299): `geojson-feature`. Done in 35.1.0 (ADR 0487): `script`, and `if` on every processor.

## 3. Index operations

Done in 2.11 (ADR 0035): close and open, `_flush`, `_forcemerge`, `_cache/clear`, component templates and
`composed_of`, `_cat/{master,cluster_manager,pending_tasks,thread_pool,allocation,repositories,snapshots,segments,recovery}`,
`_cluster/state` and `_cluster/health/{index}` with `level=indices` and `level=shards`, `_cluster/stats`, `_cat/{nodeattrs,fielddata}`. Done in 13.2.0 (ADR 0220): search
templates and `_scripts`. Done in 14.1.0 (ADR 0222): `_source/{id}`, `_search_shards`, `_segments`, `_shard_stores`, `_cat` and `_cat/tasks`. Done in 14.3.0
(ADR 0228): search pipelines, with the seven processors that need no script and no model. Done in 14.5.0 (ADR 0227):
`_termvectors` and `_mtermvectors`. Done in 14.11.0 (ADR 0237): `GET /_settings` and `_mappings`. Done in 19.3.0 (ADR 0262): `_rank_eval`. Done in 25.2.0 (ADR 0395): the other paths that put an alias,
`_flush/synced`, `_setting/{name}`, and ISM's filtered `explain`. Done in 25.3.0 (ADR 0396): `requests_per_second`, `_rethrottle` and
`DELETE /_tasks/{id}`. Done in 25.4.0 (ADR 0397): `_nodes/usage`, `_nodes/hot_threads`, `_nodes/reload_secure_settings`, `_list` and
`_plugins/_refresh_search_analyzers`. Done in 25.5.0: `_data_stream/_modify` (ADR 0400), `_dangling`, `_filecache/prune` and the snapshot
status of some indices (ADR 0401). Done in 25.11.0: `_bulk/stream` (ADR 0403), `_upgrade`, `_cat/pit_segments`, `_cluster/settings/_describe`,
`_blockcache/prune` (ADR 0404), deployments (`_cluster/deployment`, ADR 0405) and `_plugins/_replication/{index}/_update` (ADR 0406). Done in
27.0.0 (ADR 0419, ADR 0443): `human`, YAML answers, and the other URL parameters of OpenSearch's own list, whose values are checked as OpenSearch
does. `_cluster/health` waits for nodes and copies. Done in 28.0.0 (ADR 0444): 27 cluster settings that limit searches, tables and pipelines and give new
indices their defaults, and 12 of SQL and PPL (ADR 0446). Done in 28.2.0 (ADR 0448): 24 of alerting,
index policies, rollups and notifications. Done in 28.5.0 (ADR 0451, 0452): monitors, policies, jobs and channels that belong to a team. Done in
30.0.0 (ADR 0455, 0456): `X-Request-Id`, `logger.*`, `http.tracer.*`, and limits of template searches and of the status of snapshots. Done in
30.1.0 (ADR 0457): the circuit breakers `in_flight_requests`, `fielddata` and `parent`. Done in
30.1.0 (ADR 0458): 14 settings of how shards are spread over nodes (`cluster.routing.allocation.*`). Done in
30.2.0 (ADR 0459): monitors that ask with PPL, and their seven settings; eighteen settings under their old
names `opendistro.*` (ADR 0460); a history of what index policies did (ADR 0461), and
their wait before they try again (ADR 0462). Done in
30.3.0 (ADR 0463): the histories of alerting roll over, with ten settings and three more old names. Done in
31.0.0 (ADR 0464): monitors that watch ten APIs of a cluster, and of other clusters; the counters of `_stats`, with all columns of
`_cat/indices`, `_cat/shards` and `_cat/nodes` (ADR 0465). Done in 32.0.0: a limit of the number and speed of shard copies, while writes go on (ADR 0468), and read-only snapshot repositories with a limit of their speed (ADR 0469). Done in
33.0.0 (ADR 0471): no new indices while every disk is full, a time limit for SQL and PPL, a limit of parallel snapshots, and messages of the caller to a channel. Still missing:

| Missing | Note |
|---|---|
| A `.tasks` index, tasks for requests other than by-query and reindex | The tasks API keeps the last 1000 results in memory (ADR 0041); in a cluster a request runs as a parent task with a child per data node (ADR 0098) |
| `_tier` | Occasional |
| The index setting `index.codec.compression_level` | Refused with a 400, `unknown setting`, as OpenSearch does with every codec it has without plugins. `index.percolator.map_unmapped_fields_as_text` is done (20.3.0, ADR 0291), and so are `index.routing.allocation.enable` and `index.routing.rebalance.enable` (23.4.0, ADR 0308) |
| ISM's other actions, conditions and requests | `snapshot` done in 3.34.0 (ADR 0073), those that change the index in 7.11.0 (ADR 0152), `alias`, `allocation`, `notification`, `rollup` (jobs like OpenSearch's in 25.0.0, ADR 0393), `transform` and `shrink` in 23.1.0 (ADR 0305, 0306), the `cron`, `no_alias` and `min_state_age` conditions, `error_notification`, `change_policy`, `retry` and `simulate` in 23.4.0 (ADR 0307), `any_of`, `prevent_empty_rollover` and `copy_alias` of `rollover` in 24.1.0 (ADR 0392) |

## 4. Mappings and queries

Done in 2.11 (ADR 0035): `ip` (term, CIDR, terms, range, sort, terms and cardinality aggregations), `geo_point`
(`geo_bounding_box`, `geo_distance`), and the `composite` and `date_range` aggregations; `multi_terms` in 2.12.
Still missing:

| Missing | Note |
|---|---|
| Field type `star_tree` | `sparse_vector` is done in 38.1.0 (ADR 0512), `semantic` is done in 37.7.0 (ADR 0510), `derived` is done in 37.2.0 (ADR 0503), `xy_point` and `xy_shape` are done (22.8.0, ADR 0298), and `hll` (25.1.0, ADR 0394) |
| Stored scripts in `index.similarity` | Refused with a 400. Inline ones, and the filters `condition` and `predicate_token_filter`, are done in 36.3.0 (ADR 0494). Custom analyzers are done in 7.7.0 (ADR 0140), and the filters that add words, such as `synonym` and `ngram`, in 7.10.0 (ADR 0147); normalizers in 7.12.0 (ADR 0155); every stemmer and `dictionary_decompounder` in 10.0.0 (ADR 0201); `min_hash` in 19.7.0 (ADR 0266), `hunspell` (ADR 0267) and word lists from files (ADR 0268) in 19.8.0, `hyphenation_decompounder` (ADR 0269) in 19.9.0, `delimited_payload`, `delimited_term_freq` and `type_as_payload` (ADR 0270) and `concatenate_graph` (ADR 0271) in 19.10.0 |
| Queries: none left out | The deprecated `common` is done in 37.5.0 (ADR 0507). `template` is done in 37.2.0 (ADR 0502). Scripts in queries are done in 36.1.0 (ADR 0488), `hybrid` is done (22.5.0, ADR 0296), `neural` in 22.7.0 (ADR 0341), `neural_sparse` in 22.9.0 (ADR 0344), `rank_feature` is done (14.6.0, ADR 0233), `percolate` in 14.13.0 (ADR 0240), `intervals` in 15.4.0 (ADR 0245), `span_*` in 16.1.0 (ADR 0246), `more_like_this` in 16.3.0 (ADR 0249), `distance_feature` and `terms` with values from documents in 17.1.0 (ADR 0251). `knn`, and `script_score` with `knn_score`, are done (12.1.0, ADR 0187) |
| Aggregations: none left out | the `holt` and `holt_winters` models of `moving_avg`, with `predict` and `minimize`, are done in 37.1.0 (ADR 0500). `scripted_metric` and `script` are done in 36.2.0 (ADR 0489), `hdr` percentiles, and grids and `geo_bounds` on `geo_shape`, are done (23.6.0, ADR 0356), `geohex_grid` too (22.8.0, ADR 0299). `composite` has `missing_bucket` and `missing_order` since 15.2.0 (ADR 0244), `geotile_grid` as a source since 19.4.0 (ADR 0263), and orders addresses as numbers (ADR 0242). `children` and `parent` are done (14.9.0, ADR 0232) |
| Search body: `ext` for other plugins than `rerank`, `ml_inference`, `ubi` and `generative_qa_parameters` | Refused with a 400. `profile` is done (ADR 0183); `nested` and `_geo_distance` in `sort`, `terms_set` and `collate` in 14.7.0 (ADR 0230), `_script` in `sort` and `script_fields` in 36.1.0 (ADR 0488) |
| `BigDecimal`, `java.text`, vectors in `doc` | Scripts in updates, `_update_by_query` and `_reindex` (ADR 0486), and in ingest pipelines (ADR 0487) are done in 35.1.0, in searches (ADR 0488) in 36.1.0, in aggregations (ADR 0489) in 36.2.0, in similarities, token filters and `intervals` (ADR 0494) and in search pipelines and transforms (ADR 0496) and learning to rank (ADR 0497), and in the language `expression` (ADR 0499) in 36.3.0 |

## 5. Other plugins

| Plugin | Endpoints | Edge relevance |
|---|---|---|
| SQL and PPL | `_plugins/_sql` beyond `SELECT` with expression columns (functions, `CASE` and `CAST` in 14.10.0, ADR 0236) and conditions and orders on them (14.12.0, ADR 0238), groups and aggregates of them (15.0.0, ADR 0239), `JOIN` and subqueries (22.1.0, ADR 0331, ADR 0332), window functions (26.1.0, ADR 0418), and the catalog (ADR 0046, ADR 0047), `_plugins/_ppl` beyond `where`, `fields`, `sort`, `head`, `rename`, `stats`, `eval`, `dedup`, `top`, `rare` (ADR 0048, ADR 0050) the 14 commands on rows (ADR 0408) and the seven that read several searches of 25.11.0 (ADR 0409), the eight for charts and lists of 26.0.0 (ADR 0414) with the functions of lists, JSON and text (ADR 0415), the nine that make rows and values (ADR 0416), `patterns` and `graphlookup` (ADR 0417), and searches in brackets in conditions (28.1.0, ADR 0447), those that learn, `kmeans`, `ad` and `ml` (34.1.0, ADR 0484), and search terms beside `source=`, `explain` and `rest` (35.0.0, ADR 0485), which leaves the explanation of joins and subqueries. `_explain`, `stats` and `_plugins/_query/settings` are done in 25.6.0 (ADR 0402), full-text functions, `_score` and `highlight` in 25.11.0 (ADR 0407). Prometheus servers as data sources, and PromQL through `_plugins/_directquery`, are done in 39.0.0 (ADR 0513); SQL over metrics and the sources that need Spark are left | Dashboards' Query Workbench, PPL in Discover |
| Of ML Commons, batches | `_plugins/_ml/models/{id}/_batch_predict` | Models behind a connector are there since 22.0.0 (ADR 0340), and vectors from them in writes and searches (ADR 0341). Models run inside Edgewit in 22.7.0 (ADR 0342), rank hits with `rerank` (ADR 0343), and find words for `neural_sparse` in 22.9.0 (ADR 0344), and answer any question of a pipeline with `ml_inference` in 22.10.0 (ADR 0345). They answer questions out of the hits, and remember conversations, in 23.5.0 (ADR 0350). Agents have them use searches and other tools in 23.5.0 (ADR 0351), and an MCP server lends these to other programs (ADR 0352). Memory containers learn facts from what is said in 23.5.0 (ADR 0353), and old ones run out in 23.7.0. Statistics and profiles are there since 25.12.0 (ADR 0371), and those of neural search (ADR 0372). Limits on calls (ADR 0373), uploads in chunks (ADR 0374) and streams (ADR 0375) are there since 25.12.0. `_train`, `_train_predict` and `_predict` of k-means, the regressions and random cut forests, and `_execute` of `anomaly_localization` are there since 34.1.0 (ADR 0484), without `metrics_correlation`, which needs PyTorch. Agents write the queries of searches since 37.4.0 (ADR 0506) |
| Anomaly detection and forecasting: insights, PPL as a source, other clusters, `flatten_custom_result_index`, their settings | `_plugins/_anomaly_detection/insights` | Detectors are done in 23.0.0 (ADR 0346), forecasters and `_suggest` in 38.0.0 (ADR 0511) |
| `cluster.indices.replication.strategy` | The default replication of new indices | Segment replication itself is done (3.46.0, ADR 0100) |
| Reporting | | Asynchronous search is done (22.3.0, ADR 0320), without partial results, and so are index transforms (22.5.0, ADR 0321), with `scripted_metric` since 37.0.0 (ADR 0496). The saved objects of observability are done in 25.4.0 (ADR 0398), GeoJSON uploads (ADR 0440) and datasources of `ip2geo` (ADR 0441) in 25.7.0, and workload groups in 25.8.0 (ADR 0410), with their rules (ADR 0411). The top searches of query insights are done too (ADR 0412), and so are its running searches, settings and health (ADR 0413), its groups of similar searches (ADR 0453) and its history (ADR 0454). Flow Framework is done (ADR 0430) but for one of its templates, which needs a model that AWS has retired; those for images came in 38.1.0 (ADR 0512) |
| Security analytics: threat intelligence, rules that come with the server | `_plugins/_security_analytics` | Sigma rules, detectors, findings and alerts (ADR 0423) and correlations (ADR 0424) are done in 25.10.0 |

## 6. Security (after M19)

M19 brings OpenSearch's users, roles, role mappings, action groups, permission checks and the security REST API
(ADR 0032). Still missing, each refused rather than ignored where a request names it:

| Missing | Note |
|---|---|
| Masked doc values | `terms`, `composite` and five more aggregations and sorts have the masks of a `keyword` (16.0.0, ADR 0247); so have scripts, `collapse`, `top_hits` and the significance aggregations (vNEXT, ADR 0521). Masked numbers, dates, addresses and `text` with `fielddata` get a 403 |
| `_update_by_query` for a user whose roles hide or mask fields | Refused with a 403, because OpenSearch's loses the hidden values; point in time, `_reindex` and `_delete_by_query` apply the roles, and `_update_by_query` applies `dls` (15.1.0, ADR 0243) |
| `plugins.security.allow_now_in_dls`, `plugins.security.system_indices.*` | `now` in a `dls` works always; the others are not there. Requests of the security API can be switched off (39.2.0, ADR 0515). `dfm_empty_overrides_all`, `dls.write_blocked`, immutable and protected indices, acting as another user and an expression for passwords are in (39.1.0, ADR 0514) |
| Client certificates that `directoryName`, `registeredID` or `otherName` identify | All ways to sign in are in: JSON Web Tokens (9.0.0, ADR 0172), OpenID Connect (10.0.0, ADR 0173), LDAP and Active Directory (10.0.0, ADR 0192), SAML (10.0.0, ADR 0193), requests without credentials (21.1.0, ADR 0310), proxies (22.4.0, ADR 0311), client certificates (22.4.0, ADR 0312), with revocation lists (39.2.0, ADR 0515), and Kerberos (22.4.0, ADR 0313). A domain of `config.yml` that asks for something else stops the start |
| The data stream and `kafka` audit sinks | The audit log is in 3.41.0, `resolve_bulk_requests` in 39.2.0 (ADR 0515), watched document reads and writes (`COMPLIANCE_DOC_*`) in 3.44.0, security configuration and settings changes after it, and the `webhook` and `external_opensearch` sinks in 3.45.0, and `COMPLIANCE_EXTERNAL_CONFIG` in 10.0.0 (ADR 0076) |
| `api/migrate`, `api/validate`; other methods of `api/cache` | "no handler found", like any unknown path. OpenSearch 3.10 has no `api/migrate`, no `api/validate` and only `DELETE api/cache` either, though its specification lists them. `api/nodesdn` is done (33.1.0, ADR 0474). `api/allowlist` is done (25.10.0, ADR 0420). `api/securityconfig` and `api/cache` are done (23.9.0, ADR 0364), changes of `api/securityconfig` and `api/tenancy/config` too (25.10.0, ADRs 0421 and 0422), and `api/ssl/*`, `api/certificates`, tokens on behalf of a user, service accounts and `whoami` in 25.4.0 (ADR 0399) |

## 7. Accepted without effect

These are validated, kept and shown, and change nothing. A client that relies on one gets no protection from it:

- Index settings: the ones of ADR 0104 and ADR 0285, such as `index.codec` and `index.merge.policy.max_merged_segment`.
- `index.ingestion_source.num_processor_threads`, `internal_queue_size`, `warmup.*`, `pointer_based_lag_update_interval` and consumer properties that tune OpenSearch's Kafka client (ADR 0490).

## 8. Order

The order of the open work is on the [roadmap](../site/src/content/docs/project/roadmap.md), and what each release brought
on the [releases page](../site/src/content/docs/project/releases.mdx).
