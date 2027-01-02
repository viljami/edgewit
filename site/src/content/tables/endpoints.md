| Method and path | OpenSearch API |
|---|---|

| `GET /`, `HEAD /` | Cluster info, with the configured `cluster.name` and `node.name` |

| `GET /favicon.ico` | The icon that a browser shows; it needs no password (35.0.0) |

| `GET /_cluster/health` | With `ensure_node_weighed_in`, [whether this node takes searches](../../guides/clustering/#share-searches-between-zones) (33.2.0). Cluster health: `green`; `yellow` while a replica is unassigned; `red` while recovering (a new node without an index too since 28.4.0) or while a primary is unassigned. `wait_for_status` and `wait_for_no_relocating_shards`; `wait_for_nodes`, `wait_for_active_shards` and `wait_for_no_initializing_shards` wait too (27.0.0) |

| `GET`, `PUT /_cluster/settings` | Cluster settings (a common subset, validated and kept); `"search.insights.*": null` removes all that fit (25.13.0) |

| `POST`, `DELETE /_cluster/voting_config_exclusions`, `POST …/{node_name}` | Voting configuration exclusions, in a cluster |

| `GET /_nodes[/{node_id}][/{metric}]`, `/_nodes/{node_id}/info/{metric}` (25.4.0) | Nodes info: `settings`, `http`, `plugins` |

| `GET /_nodes[/{node_id}]/usage[/{metric}]` | How often clients called each API of a node and how often its searches aggregated, since it started (25.4.0) |

| `GET /_nodes[/{node_id}]/hot_threads`, `/_cluster/nodes[/{node_id}]/hot_threads` | [The busiest threads](../../guides/slow-searches/#busy-threads) of each node, as text, with `threads`, `interval` and `ignore_idle_threads` (25.4.0) |

| `POST /_nodes[/{node_id}]/reload_secure_settings` | Answers as OpenSearch without a keystore password; password files are read whenever they are needed (25.4.0) |

| ✅ `GET /_nodes[/{node_id}]/stats[/{metric}[/{index_metric}]]` | Nodes stats: `indices`, `os`, `process`, `fs`, `breaker` (all four since 30.1.0), `indexing_pressure`, `thread_pool` (`search`), `adaptive_selection` and `weighted_routing` (11.0.0), `search_backpressure` (28.3.0), `admission_control` and `resource_usage_stats` (28.4.0), [`ingest`](../../guides/ingestion/#count-what-a-pipeline-does), `script`, `script_cache` and `http` (37.3.0); the JVM and transport metrics are left out |

| `GET /_prometheus/metrics` | The Prometheus exporter plugin's metrics, under its names and labels: cluster and index health, node and index statistics, process, OS and file system |

| `GET /_cluster/health/{index}`, `level=indices`, `level=shards` | Health of some indices, per index and per shard (shards: 7.7.0) |

| `GET /_cluster/stats`, `/_cluster/stats/{metric}/{index_metric}/nodes/{node_id}` | Shards, documents, field types, memory and disk of the whole cluster (7.7.0) |

| `GET /_cluster/pending_tasks` | The cluster manager's task queue |

| `GET /_remote/info` | Remote clusters set in `cluster.remote.<alias>.*` (`seeds`, `mode`, `proxy_address`, `skip_unavailable`) and whether each answers; a remote is another Edgewit cluster, reached at its transport (3.45.0) |

| `_plugins/_replication/{index}/_start`, `_pause`, `_resume`, `_stop`, `_status`, `_update` | Cross-cluster replication in a cluster: a read-only follower index replays its leader on a remote cluster, with the plugin's states, block and errors. Leaders of any size (3.45.0); a follower's own `settings` in `_start` and `_update` (25.11.0) |

| `_plugins/_replication/_autofollow`, `autofollow_stats` | Auto-follow rules in a cluster: a follower for every leader index a pattern matches, named by `follower_index_pattern`, with the plugin's validation and stats. (3.45.0); a rule's `settings` go to its followers (25.11.0) |

| `_plugins/_replication/follower_stats`, `leader_stats` | The plugin's replication stats: followers by state and their counts on the cluster manager, leader counts summed over every node. Counted in memory; translog and throttle counts are 0 (3.45.0) |

| `alias:index` in `_search`, `_count` and `_msearch` | Cross-cluster search in a cluster: remote hits named `alias:index`, `_clusters`, `skip_unavailable`, and the remote's own roles checked; reduced as `ccs_minimize_roundtrips=false`. Not with `collapse`, `top_hits`, scroll or point in time (3.45.0; `_count` and `_msearch` 3.47.0) |

| `GET`, `POST /_cluster/allocation/explain` | Why a shard copy is unassigned or stays where it is, with the deciders that say no (`same_shard`, `filter`, `disk_threshold`, `awareness`, ...) |

| `PUT`, `GET`, `DELETE /_cluster/routing/awareness/{attribute}/weights`, `DELETE /_cluster/routing/awareness/weights` | [The share of the searches each zone gets](../../guides/clustering/#share-searches-between-zones) (11.0.0) |

| `PUT /_cluster/decommission/awareness/{attribute}/{value}`, `GET /_cluster/decommission/awareness/{attribute}/_status`, `DELETE /_cluster/decommission/awareness` | [Take a zone out of service](../../guides/clustering/#take-a-zone-out-of-service) and bring it back, with `delay_timeout` and `no_delay` (11.0.0) |

| `GET /_cluster/deployment`, `GET /_cluster/deployment/{deployment_id}`, `POST /_cluster/deployment/{deployment_id}/{action}` | [Move the primaries off the nodes](../../guides/clustering/#replace-nodes) that you are about to stop: `drain` and `finish` (25.11.0) |

| `POST /_cluster/reroute` | `move`, `cancel`, `allocate_replica`, `allocate_stale_primary` and `allocate_empty_primary`, with `dry_run` and `explain` |

| `GET /_recovery`, `GET /{index}/_recovery` | How each shard copy recovered: from its own files, copied whole, or caught up with the operations it missed |

| ✅ `POST /_remotestore/_restore`, `GET /_remotestore/stats/{index}[/{shard}]` | [Shards kept in object storage](../../guides/clustering/#keep-shards-in-object-storage): bring back those of a lost node, with `restore_all_shards`; uploads and downloads of each primary, with `local` (7.13.0) |

| ✅ `GET /_remotestore/metadata/{index}[/{shard}]` | [What the repository holds](../../guides/clustering/#keep-shards-in-object-storage) of each shard, also when its node is lost (32.0.0) |

| `GET /_resolve/index/{name}` | The indices and aliases a list of names and patterns resolves to |

| `GET /_cluster/state[/{metric}[/{index}]]` | Cluster state: nodes, metadata, templates, routing table, blocks |

| ✅ `GET /_cat/indices`, `/_cat/health`, `/_cat/nodes`, `/_cat/shards`, `/_cat/count`, `/_cat/aliases`, `/_cat/master`, `/_cat/cluster_manager`, `/_cat/pending_tasks`, `/_cat/thread_pool`, `/_cat/allocation`, `/_cat/nodeattrs`, `/_cat/fielddata`, `/_cat/repositories`, `/_cat/snapshots/{repository}`, `/_cat/segments`, `/_cat/segment_replication`, `/_cat/recovery`, `/_cat/templates`, `/_cat/plugins`, `/_cat/tasks` (14.1.0), and `/_cat`, which lists them (14.1.0) | `_cat` APIs, as text, `?format=json` or [`yaml`](../../guides/cat/#answers-in-yaml), with `v`, `h`, `s`, `help`, `bytes`, `time`, and `limit` and `ts` (27.0.0). `_cat/indices`, `_cat/shards` and `_cat/nodes` have [all columns of OpenSearch](../../guides/cat/#what-each-shard-did) (31.0.0). In a cluster `_cat/segments` and `_cat/recovery` list the copies of every node (12.1.0) |

| `GET /_list/indices[/{index}]`, `/_list/shards[/{index}]`, and `/_list`, which lists them | [`_cat/indices` and `_cat/shards` in pages](../../guides/cat/#thousands-of-indices), with `size`, `sort` and `next_token` (25.4.0) |

| `GET`, `PUT /_wlm/workload_group`, `GET`, `PUT`, `DELETE /_wlm/workload_group/{name}` | [Workload groups](../../guides/sharing-a-node/): searches that share limits on processors, memory and searches at once (25.8.0) |
| `GET`, `PUT /_rules/workload_group`, `GET`, `PUT`, `DELETE /_rules/workload_group/{id}` | [Rules](../../guides/sharing-a-node/#let-rules-choose-the-group) that put searches in workload groups by their indices, users and roles (25.8.0) |

| `GET /_wlm[/{node_id}]/stats[/{workload_group_id}]`, `/_list/wlm_stats` with the same parts | [What each group used](../../guides/sharing-a-node/#see-what-each-group-uses) on each node, as JSON or as a table in pages (25.8.0) |
| `GET /_insights/top_queries[/{node_id}]` | [The searches that cost most](../../guides/slow-searches/#find-the-searches-that-cost-most), by time, processor or memory (25.8.0), [similar ones together](../../guides/slow-searches/#count-similar-searches-together) and for days (30.0.0) |
| `GET /_insights/live_queries` | [The searches that run now](../../guides/slow-searches/#stop-a-search), with what they used so far (25.13.0) |
| `GET`, `PUT /_insights/settings`, `GET /_insights/settings/{metric}`, `GET /_insights/health_stats` | The settings of query insights, and how many searches each node keeps (25.13.0) |

| `POST /_plugins/_refresh_search_analyzers/{index}` | [Reads changed files of synonyms and stop words again](../../guides/custom-analyzers/#words-from-files) while the index stays open (25.4.0) |

| `GET /_tasks`, `GET`, `DELETE /_tasks/{task_id}`, `POST /_tasks[/{task_id}]/_cancel` | Follow and cancel searches (25.13.0), and `_reindex`, `_delete_by_query` and `_update_by_query`, which `wait_for_completion=false` runs in the background, in a cluster as a parent task with a child on every data node (3.45.0); results are kept in memory, not in a `.tasks` index |

| `PUT`, `GET`, `HEAD`, `DELETE /{index}` | Create, get, check and delete indices |

| `POST /{index}/_close`, `POST /{index}/_open` | Close and open indices |

| `POST /{index}/_tier/warm`, `…/_tier/hot`, `POST /_tier/_cancel/{index}` | [Move an index to cheaper nodes](../../guides/clustering/#old-indices-on-cheaper-nodes) and back while it is used. In OpenSearch they are experimental, and answer only with a feature flag (vNEXT) |

| `GET /{index}/_tier`, `GET /_tier/all` | How far an index is with its move, and all that move (vNEXT) |

| `POST /{index}/_scale` | Leave an index only its [search replicas](../../guides/clustering/#nodes-that-only-search), or bring the other copies back (10.0.0) |

| `PUT /{index}/_block/{block}` | Turn on a [block](../../guides/configuration/#block-an-index): `write`, `read`, `read_only` or `metadata` (7.9.0) |
| `POST`, `PUT /{index}/_clone/{target}`, `/_split/{target}`, `/_shrink/{target}` | [A new index of a finished one](../../guides/configuration/#change-the-number-of-shards), with as many, more or fewer shards (7.9.0) |

| `POST [/{index}]/_flush`, `/_flush/synced` (25.2.0), `/_forcemerge`, `/_cache/clear` | Flush (a commit), force merge to `max_num_segments`, clear the [request cache](../../guides/aggregations/#the-same-question-again) (32.0.0; until then there was none) |

| `GET`, `POST [/{index}]/_upgrade` | What an older version wrote: nothing, because Edgewit reads its segments as they are. `POST` commits, and names the version of each index (25.11.0) |

| `GET [/{index}]/_segments`, `/_shard_stores` | The segments of each shard copy; the nodes that hold the copies of shards that are not `green`, or of all with `status=all` (14.1.0) |

| `GET`, `POST [/{index}]/_search_shards` | The shard copies a search reads, for a `preference`, a `routing` (14.1.0) and a `slice` (23.10.0) |

| `PUT`, `POST`, `GET /{index}/_mapping`, `GET /_mapping` | Add fields; get mappings. `_mappings` is the same (14.11.0). `write_index_only` adds the fields to the write index of an alias (27.0.0) |

| `GET [/{index}]/_mapping/field/{fields}` | The mapping of single fields, by full name or `*` pattern (12.0.0) |

| `PUT`, `GET [/{index}]/_settings`, `GET [/{index}]/_settings/{name}`, `GET /{index}/_setting/{name}` (25.2.0) | Get and change index settings, with `flat_settings`; without an index, those of every index (14.11.0). `preserve_existing` changes only the settings an index does not have yet (27.0.0) |

| `GET`, `POST /_plugins/_sql` | SQL `SELECT` of fields, `*`, [expressions](../../guides/sql/#functions) (arithmetic, `CASE`, `CAST`, and 137 functions) and [aggregates](../../guides/sql/#groups), with `DISTINCT`, `WHERE`, `GROUP BY`, `HAVING` and `ORDER BY` on fields and expressions, [full-text functions](../../guides/sql/#search-the-text) such as `match`, `_score` and `highlight` (25.11.0), [`JOIN`](../../guides/sql/#joins) and [subqueries](../../guides/sql/#subqueries), `LIMIT` and `OFFSET`; `SHOW TABLES` and `DESCRIBE`; answered in `jdbc`, `csv` or `raw`, and paged with `fetch_size` and a cursor |

| `POST /_plugins/_sql/close` | Frees a cursor that `fetch_size` opened |

| `POST /_plugins/_ppl` | PPL `source=` with `where`, also with [full-text functions](../../guides/sql/#search-the-text) (25.11.0), `fields`, `sort`, `head`, `rename`, `stats ... by` with [`span`](../../guides/sql/#groups), `eval`, `dedup`, `top`, `rare` and [29 more commands](../../guides/ppl/), `join` (25.11.0) and `timechart` (26.0.0) among them, and [functions](../../guides/ppl-functions/) of lists, JSON and text (26.0.0), answered in `jdbc`, `csv` or `raw` |

| `POST /_plugins/_sql/_explain`, `/_plugins/_ppl/_explain` | [What a statement searches](../../guides/sql/#see-what-a-statement-does), and what is done with the hits (25.6.0) |

| `GET`, `POST /_plugins/_sql/stats`, `/_plugins/_ppl/stats` | How many statements a node got, refused and failed at (25.6.0) |

| `PUT /_plugins/_query/settings` | [Switches SQL or PPL off](../../guides/sql/#switch-a-language-off) (25.6.0) |

| ✅ `GET`, `POST`, `PUT`, `PATCH /_plugins/_query/_datasources`, `GET`, `DELETE …/{name}` | [Prometheus servers whose metrics PPL reads](../../guides/prometheus-in-ppl/) (39.0.0) |

| ✅ `POST /_plugins/_directquery/_query/{source}`, `GET`, `POST`, `DELETE /_plugins/_directquery/_resources/{source}/{path}` | [PromQL, and the labels, rules, alerts and silences](../../guides/prometheus-in-ppl/#ask-in-promql) of a data source (39.0.0) |

| `GET`, `POST [/{index}]/_validate/query` | Whether a query is valid; with `explain`, each index's query [as Lucene shows it](../../guides/how-a-query-is-read/) (`multi_match`, dates and missing fields as in OpenSearch since 19.2.0), without the `dls` filter of the user's roles (3.55.0). In a cluster too, on the shards' nodes (3.45.0) |

| `GET`, `POST /{index}/_explain/{id}` | Whether a document matches, and the explanation of its score (BM25 for text queries). With `_source` or `stored_fields` also the document, under `get` (24.0.0). In a cluster too, on the document's node (3.45.0) |

| `GET`, `POST /{index}/_termvectors[/{id}]`, `[/{index}]/_mtermvectors` | The words of documents, stored or in the request, with places, counts and `filter` (14.5.0, see [The words of a document](../../guides/words-of-a-document/)) |

| `GET`, `POST [/{index}]/_analyze` | The tokens of a text: the built-in analyzers, those of the index, a field's analyzer, a `normalizer` (7.12.0), or a `tokenizer` with `char_filter`s and `filter`s (7.7.0), with offsets, types, positions and `explain` |

| `GET`, `POST [/{index}]/_field_caps` | Field capabilities: type, `searchable` and `aggregatable` per field, with `fields` patterns, `include_unmapped`, `ignore_unavailable` and an `index_filter` in the body (22.11.0) |

| ✅ `GET /_stats`, `GET /{index}/_stats[/{metric}]` | Index statistics: all sixteen metrics, `level`, `fields` and [what each shard did](../../guides/cat/#what-each-shard-did) (31.0.0), with [`groups`](../../guides/slow-searches/#which-page-searches-the-most) of searches (19.1.0) |

| `POST /_aliases`, `PUT`, `POST`, `DELETE /{index}/_alias/{name}`, `GET /_alias[/{name}]` | Aliases of indices, with a filter, a write index or a `routing` (7.9.0), of data streams (8.1.0), and hidden from wildcards with `is_hidden` (23.10.0); also put by `PUT /_alias`, with the names in the body, and by `/_aliases/{name}` (25.2.0) |

| `PUT`, `POST`, `GET`, `HEAD`, `DELETE /_index_template/{name}` | Composable index templates, with `composed_of` |

| `POST /_index_template/_simulate_index/{index}`, `POST /_index_template/_simulate[/{name}]` | [What an index would get](../../guides/index-templates/#try-it-first) from the templates (19.1.0) |

| `PUT`, `POST`, `GET`, `HEAD`, `DELETE /_component_template/{name}` | Component templates |

| `PUT`, `POST`, `GET`, `HEAD`, `DELETE /_template/{name}`, `GET /_template` | [Legacy index templates](../../guides/clients/#legacy-templates), for an index that no composable one matches (10.0.0) |

| `PUT`, `GET`, `DELETE /_synonyms/{set}` and `/_synonyms/{set}/{rule}`, `GET /_synonyms` | [Synonyms](../../guides/custom-analyzers/#change-synonyms-with-a-request) that change without closing an index (8.0.0); OpenSearch does not have them |

| `PUT`, `GET`, `DELETE /_data_stream/{name}`, `GET /_data_stream` | Data streams: created here or by the first write to a name whose template has `data_stream`, over hidden indices `.ds-<name>-000001` (6.1.0) |

| `GET /_data_stream[/{name}]/_stats` | Backing indices, bytes and the latest timestamp of each stream (6.1.0) |

| `POST /_data_stream/_modify` | [Move an existing index](../../guides/ingestion/#move-an-index-into-a-stream) into a stream, or out of it (25.5.0) |

| `POST /{alias}/_rollover[/{new_index}]`, `POST /{stream}/_rollover` | Rollover of an alias, or of a data stream (6.1.0), with conditions |

| ✅ `PUT`, `POST /{index}/_doc/{id}`, `POST /{index}/_doc` | Index a document, also with the [`version` of another system](../../guides/ingestion/#keep-the-order-of-another-system) and with `require_alias` (23.0.0) |

| `PUT`, `POST /{index}/_create/{id}` | Create only; `409` if it exists |

| `GET`, `HEAD`, `DELETE /{index}/_doc/{id}` | Get, check and delete a document. A get takes `version`, `version_type`, `stored_fields`, `realtime`, `refresh` and `preference` (14.1.0) |

| `GET`, `HEAD /{index}/_source/{id}` | Only the `_source` of a document (14.1.0) |

| `GET`, `POST [/{index}]/_mget` | Multi-get, with the same parameters |

| `POST /{index}/_update/{id}` | Partial update: `doc`, `upsert`, `doc_as_upsert`, `detect_noop`, `retry_on_conflict`, `if_seq_no` and `if_primary_term` (3.50.0); [`script`](../../guides/scripts/) and `scripted_upsert` (35.1.0); `_source` answers with the document (22.2.0); [ingest pipelines](../../guides/ingestion/#pipelines-and-updates) run (33.0.0) |

| `POST /_reindex/{task_id}/_rethrottle`, the same under `_update_by_query` and `_delete_by_query` | Give a running job another [`requests_per_second`](../../guides/ingestion/#copy-and-rewrite-gently) (25.3.0) |

| ✅ `POST /{index}/_delete_by_query` | Delete by query; `routing` and `preference` choose the shards (7.6.0), and `q` with `df`, `analyzer`, `default_operator` and `lenient` can stand for the body (27.0.0). [`sort` with `max_docs`](../../guides/ingestion/#only-some-of-the-matches) takes the first of an order, and `slice`, `min_score`, `post_filter` and `terminate_after` narrow the matches (34.0.0). A document written since the last refresh is a version conflict, here and in `_update_by_query` (15.1.0) |

| ✅ `POST /{index}/_update_by_query` | Update by query: each match is indexed again with its current source and routing, or as a [script](../../guides/scripts/) leaves it (35.1.0); `routing` and `preference` choose the shards (7.6.0), and `q` can stand for the body (27.0.0); `pipeline` and those of the index run (33.0.0); `sort`, `slice` and the like as in `_delete_by_query` (34.0.0) |

| ✅ `POST /_reindex` | Reindex, with a [script](../../guides/scripts/) from 35.1.0: `source` with `query`, `size` and, from 34.0.0, `sort`, `slice`, `min_score`, `post_filter` and `terminate_after`, `dest` with `op_type`, `pipeline`, `routing` (7.6.0) and `version_type` (23.0.0), `max_docs`, `conflicts`; [from another cluster](../../guides/moving-from-opensearch/) with `source.remote` and `source._source` (6.2.0), which waits for a cluster that is away for a while (32.0.0) |

| `PUT`, `POST`, `GET`, `DELETE /_snapshot/{repository}`, `GET /_snapshot` | Snapshot repositories of type `fs` (under `path.repo`), `s3` (Amazon S3 or a store that speaks its API, such as MinIO), `azure` and `gcs`; credentials come from environment variables, never from repository settings |

| `POST /_snapshot/{repository}/_verify`, `POST /_snapshot/{repository}/_cleanup` | Check that every node can use the repository; remove data no snapshot needs |

| `PUT`, `POST`, `GET`, `DELETE /_snapshot/{repository}/{snapshot}` | Take (incremental, in the background with `wait_for_completion=false`, with `metadata` and the global state), list and delete snapshots |

| `GET /_snapshot[/{repository}[/{snapshot}]]/_status`, `PUT /_snapshot/{repository}/{snapshot}/_clone/{target}` | Snapshot status per shard; clone some of a snapshot's indices |

| `GET /_snapshot/{repository}/{snapshot}/{index}/_status` | The status of some indices of a snapshot (25.5.0) |

| `GET /_cat/pit_segments[/_all]` | [The segments that points in time hold](../../guides/cat/#disk-space-that-points-in-time-hold) (25.11.0) |

| `POST /_blockcache/prune` | Names the `warm` nodes; none has the cache that a plugin of OpenSearch brings (25.11.0) |

| `POST /_filecache/prune` | [Empty the cache](../../guides/backups/) of searchable snapshots (25.5.0) |

| `GET /_dangling`, `POST`, `DELETE /_dangling/{index_uuid}` | An empty list: no index of a node is unknown to its cluster (25.5.0) |

| `POST /_snapshot/{repository}/{snapshot}/_restore` | Restore, with `indices`, `rename_pattern`, `rename_replacement`, `include_aliases`, `include_global_state`, `index_settings` and `ignore_index_settings`; with `"storage_type": "remote_snapshot"` the index is [searched from the snapshot](../../guides/backups/#search-a-snapshot-without-restoring-it) (7.13.0) |

| ✅ `POST /_bulk`, `POST /{index}/_bulk` | `index`, `create`, `update` and `delete` actions, each with its own `if_seq_no` and `if_primary_term` (3.50.0), `version`, `version_type`, `op_type` and `require_alias` (23.0.0); an `update` with `_source` answers with its document (22.2.0) |

| `POST`, `PUT [/{index}]/_bulk/stream` | [A `_bulk` that stays open](../../guides/ingestion/#one-request-that-stays-open): each batch is answered while the client still sends, by `batch_size` and `batch_interval` (25.11.0). Needs no plugin |

| ✅ `POST /{index}/ingestion/_pause`, `POST /{index}/ingestion/_resume`, `GET /{index}/ingestion/_state` | An index that [reads a Kafka topic](../../guides/reading-from-kafka/) or an [Amazon Kinesis stream](../../guides/reading-from-kinesis/): halt it, have it go on, also from another offset or time, and see where each shard is (35.1.0) |

| `POST [/{index}]/_otlp/v1/metrics` | [OpenTelemetry metrics](../../guides/metrics/), a document for each data point (10.0.0). Not in OpenSearch |

| `POST [/{index}]/_prometheus/api/v1/write` | [Prometheus remote write](../../guides/metrics/#from-a-prometheus) 1.0, a document for each sample (10.0.0). Not in OpenSearch |

| ✅ `GET`, `POST [/{index}]/_search` | Search, with `q` (a `query_string` that replaces the body's query, with `df` and `default_operator`), `preference` (`_shards:…`, and in a cluster `_primary`, `_replica`, `_local`, `_only_nodes:…`, custom strings, ...), `search_type=dfs_query_then_fetch` (over every node of a cluster since 12.1.0), and `sort`, `version`, `seq_no_primary_term`, `track_scores` and `allow_partial_search_results` in the URL (7.4.0); `typed_keys`, `size`, `from`, `stored_fields` and `docvalue_fields` too, and `request_cache`, `batched_reduce_size` and others that change nothing here (13.2.0) |

| `GET`, `POST [/{index}]/_count` | Count, with `q`, and `min_score` and `terminate_after` in the URL (7.6.0) |

| `?scroll=` on `_search`, `GET`, `POST`, `DELETE /_search/scroll` | Scroll: pages over the index as it was when the scroll opened, with an exact total (5.2.0) and `slice` for parallel reads (3.45.0); in a cluster too, continued or freed through any node (3.45.0) |

| `POST /{index}/_search/point_in_time`, `GET`, `DELETE /_search/point_in_time/_all`, `DELETE /_search/point_in_time` | Point in time; search it with `pit` in a `/_search` body. In a cluster too, used or freed through any node (3.45.0). Each search applies the roles of its own user (15.1.0) |

| `GET`, `POST [/{index}]/_msearch` | Multi-search, with `typed_keys`, `rest_total_hits_as_int` and `search_type` in the URL, and `ignore_unavailable` and `allow_no_indices` in a header (13.2.0) |

| `GET`, `POST [/{index}]/_search/template`, `[/{index}]/_msearch/template`, `/_render/template[/{id}]` | [Search templates](../../guides/search-templates/) in mustache (13.2.0) |

| `GET`, `POST [/{index}]/_rank_eval` | [How well searches rank](../../guides/measuring-a-ranking/) rated documents: `precision`, `recall`, `mean_reciprocal_rank`, `dcg`, `expected_reciprocal_rank`, with templates (19.3.0) |

| `PUT`, `POST /_scripts/{id}[/{context}]`, `GET`, `DELETE /_scripts/{id}` | Stored search templates (`mustache`, 13.2.0) and [scripts](../../guides/scripts/) (`painless`, 35.1.0) |
| `GET`, `POST /_scripts/painless/_execute`, `GET /_scripts/painless/_context` | Try out a [script](../../guides/scripts/); the classes and methods that scripts may use (35.1.0) |
| `GET /_script_language`, `GET /_script_context` | The script languages, what each is for, and the methods of its scripts (23.8.0) |

| `PUT`, `GET`, `DELETE /_search/pipeline/{id}`, `GET /_search/pipeline` | [Search pipelines](../../guides/search-pipelines/) with 19 processors, `?search_pipeline=` and `index.search.default_pipeline` (14.3.0) |

| `POST /_refresh`, `POST /{index}/_refresh` | Refresh |

| ✅ `PUT`, `GET`, `DELETE /_ingest/pipeline/{id}`, `GET /_ingest/pipeline`, `GET`, `POST /_ingest/pipeline[/{id}]/_simulate`, `GET /_ingest/processor/grok` | Ingest pipelines, with `?pipeline=` on writes and `_bulk`, `dest.pipeline` in `_reindex`, `index.default_pipeline` and `index.final_pipeline`. A pipeline can [split a document into many](../../guides/ingestion/#one-document-into-many) (9.0.0). See [Ingest pipelines](../../guides/ingestion/#ingest-pipelines) |

| `POST [/{index}]/_plugins/_asynchronous_search`, `GET`, `DELETE /_plugins/_asynchronous_search/{id}`, `GET /_plugins/_asynchronous_search[/_nodes/{node}]/stats` | [Searches that go on without their client](../../guides/long-searches/), with a result to fetch later (22.3.0) |

| `/_plugins/_rollup/jobs/…` | [Rollups](../../guides/rollups/): summaries of old measurements that answer the same aggregations, with `_start`, `_stop` and `_explain`; by cron, by month and in a time zone, on every node (25.0.0); with distinct counts (25.1.0); [each team's own](../../guides/users-and-roles/#keep-teams-apart) (28.5.0) |

| `/_plugins/_transform/…` | [Transforms](../../guides/transforms/): a document for each group of documents, once or continuously, with `_preview` and `_explain` (22.5.0); [each team's own](../../guides/users-and-roles/#keep-teams-apart) (28.5.0) |

| `/_plugins/_ism/…` | Index State Management: `rollover`, `delete` and `snapshot` actions; `read_only`, `read_write`, `force_merge`, `replica_count`, `index_priority`, `close` and `open` (7.11.0); `alias`, `allocation`, `notification`, `rollup`, `transform` and `shrink` (23.1.0); `any_of`, `prevent_empty_rollover` and `copy_alias` of `rollover` (24.1.0); the conditions `max_total_size` and `min_free_disk` (7.14.0), `cron`, `no_alias` and `min_state_age` (23.4.0); `change_policy`, `retry`, `simulate` and `error_notification` (23.4.0); `explain` with a filter (25.2.0); [each team's own](../../guides/users-and-roles/#keep-teams-apart) (28.5.0) |

| `/_plugins/_alerting/…` | [Alerting](../../guides/alerting/): monitors over searches, buckets and cluster metrics, with their alerts (10.0.0), over each new document, with findings, workflows of monitors, and comments on alerts (23.5.0), [monitors of a team](../../guides/alerting/#monitors-of-a-team) (28.5.0), [PPL queries](../../guides/alerting/#ask-with-ppl) (30.2.0), and [other clusters](../../guides/alerting/#watch-the-cluster-and-others) (31.0.0) |
| `/_plugins/_security_analytics/…` | [Security analytics](../../guides/security-analytics/) (25.10.0): Sigma rules (`rules`), detectors that hold each new document against them (`detectors`), their `findings/_search` and `alerts`, and `correlation/rules` that say which findings belong together (`correlations`, `findings/correlate`) |
| `/_plugins/_anomaly_detection/…` | [Anomaly detection](../../guides/anomaly-detection/): detectors that watch documents come in or look at old ones, with `_preview`, `_validate`, `_suggest`, `_profile`, `stats` and `_topAnomalies` (23.0.0) |
| ✅ `/_plugins/_forecast/…` | [Forecasting](../../guides/forecasting/): forecasters that are tried once or go on, with `_validate`, `_suggest`, `_profile`, `stats` and `_topForecasts` (38.0.0) |
| `GET /_plugins/_knn/warmup/{index}`, `POST /_plugins/_knn/clear_cache/{index}` | [Warm up](../../guides/vector-search/#warm-up-after-a-restart) vectors: read them into memory before the first search (23.9.0) |

| `GET /_plugins/_knn[/{node_id}]/stats[/{stat}]` | [How often each node searched vectors](../../guides/vector-search/#count-the-searches) (25.5.0) |
| `/_plugins/_knn/models/…` | [Trained models](../../guides/vector-search/#trained-models) that `knn_vector` fields name with `model_id` (25.9.0) |
| `/_ltr/…`, `/_plugins/_ltr/stats` | [Learning to rank](../../guides/learning-to-rank/): feature stores with features, sets and models, for the queries `sltr`, `ltr`, `match_explorer` and `term_stat` (23.2.0), with statistics of every node (25.12.0) |
| ✅ `/_plugins/_ml/agents/…`, `/_plugins/_ml/tools/…` | [Agents](../../guides/agents/) and their tools: make, change, search, remove and run them (23.5.0), and searches [in your own words](../../guides/agentic-search/) (37.4.0) |
| `/_plugins/_ml/memory_containers/…` | [The memory of agents](../../guides/agent-memory/): containers, what is said, the facts out of it, and searches for them (23.5.0) |
| `POST /_plugins/_ml/memory_containers/_retention/…`, `…/{id}/_retention/_dry_run` | [Memories that run out](../../guides/agent-memory/#memories-that-run-out): what would go, and a run now (23.7.0) |
| `/_plugins/_ml/mcp`, `/_plugins/_ml/mcp/tools/…` | [The MCP server](../../guides/mcp-server/), and the tools that it lends to other programs (23.5.0) |
| `/_plugins/_ml/memory/…` | [Conversations](../../guides/answers-from-documents/#a-conversation) and their messages: begin, list, change, search, remove (23.5.0) |
| `/_plugins/_search_relevance/…`, `/_plugins/ubi/initialize` | [Search experiments](../../guides/search-experiments/): query sets, search configurations, judgments by hand, from clicks and by a language model, experiments that compare or measure searches, their schedules, and `stats` (23.3.0) |
| ✅ `POST /_plugins/_ml/_train/{algorithm}`, `…/_train_predict/{algorithm}` | [Learn from rows of numbers](../../guides/learn-from-rows/) with k-means, linear and logistic regression and random cut forests (34.1.0) |
| ✅ `POST /_plugins/_ml/_execute/{algorithm}` | [Find the groups behind a change](../../guides/learn-from-rows/#find-the-groups-behind-a-change) of a metric with `anomaly_localization`, or add numbers with `local_sample_calculator` (34.1.0) |
| `GET`, `POST`, `PUT`, `DELETE /_plugins/_ml/controllers/{id}` | [Limits](../../guides/models/#limit-the-calls) on how often each user calls a model (25.12.0) |
| `POST /_plugins/_flow_framework/workflow`, `GET`, `PUT`, `DELETE …/workflow/{id}`, `POST …/{id}/_provision`, `…/_deprovision` | [Templates that set things up](../../guides/set-up-in-one-go/): connectors, models, agents, pipelines and indices in one go (25.12.0) |
| `GET …/workflow/{id}/_status`, `…/workflow/_steps`, `GET`, `POST …/workflow/_search`, `…/workflow/state/_search` | How far a workflow is and what it made, and what the steps need (25.12.0) |
| `POST /_plugins/_ml/models/_register_meta`, `…/models/{id}/upload_chunk/{number}` | [Models that a client sends in chunks](../../guides/models-inside-edgewit/#sent-by-a-client) (25.12.0) |
| `POST /_plugins/_ml/models/{id}/_predict/stream`, `…/agents/{id}/_execute/stream` | Answers of [models](../../guides/models/#read-the-answer-while-it-is-written) and [agents](../../guides/agents/#read-along) while they are written (25.12.0) |
| `GET /_plugins/_ml/stats`, `GET /_plugins/_ml/profile` | [How the models are doing](../../guides/models/#how-the-models-are-doing): calls, failures and how long they take (25.12.0) |
| `GET /_plugins/_neural/stats` | [How often neural search is used](../../guides/semantic-search/#how-often-it-is-used): its processors and queries on each node, and how many pipelines have them (25.12.0) |
| `/_plugins/_ml/…` | [Models over the network](../../guides/models/) (22.0.0) and [inside Edgewit](../../guides/models-inside-edgewit/) (22.7.0): connectors, models, model groups and tasks, and `_predict` |
| `POST`, `PUT /_plugins/geospatial/geojson/_upload`, `GET /_plugins/geospatial/_upload/stats` | [Upload a GeoJSON map](../../guides/ingestion/#upload-a-map) into an index, one document per feature, and count the uploads (25.7.0) |
| `/_plugins/geospatial/ip2geo/datasource`, `…/{name}`, `…/{name}/_settings` | [Places of IP addresses that the cluster keeps up to date](../../guides/ingestion/#places-that-stay-up-to-date), for the processor `ip2geo` (25.7.0) |
| `/_plugins/_observability/object`, `/_plugins/_observability/_local/stats` | [Saved notebooks, panels, queries and charts](../../guides/notebooks-and-panels/) of Dashboards' Observability (25.4.0) |

| ✅ `/_plugins/_notifications/…` | [Notification channels](../../guides/notifications/): Slack, Microsoft Teams, Amazon Chime, webhooks and email, with test messages (10.0.0) and [messages of your own](../../guides/notifications/#send-a-message-of-your-own) (33.0.0); [each team's own](../../guides/users-and-roles/#keep-teams-apart) (28.5.0) |

| `/_plugins/_sm/policies/…` | Snapshot management policies: snapshots on a cron schedule or interval, deleted by `max_age`, `max_count` and `min_count`; [each team's own](../../guides/users-and-roles/#keep-teams-apart) (28.5.0) |

| `/_plugins/<name>/…` | Forwarded to a [sidecar plugin](../../guides/plugins/) configured under that name, which cannot be the name of one of the APIs above |

| ✅ `/_plugins/_security/…` | Security plugin: `authinfo`, `health`, `dashboardsinfo`, `api/account`, `api/permissionsinfo`; users, roles, role mappings, action groups and tenants with `GET`, `PUT`, `PATCH` and `DELETE`; `api/apitokens`; `POST api/authtoken`, which gives a token for the answer of a SAML provider; `api/audit`; `api/tenancy/config` and [`api/securityconfig`](../../guides/single-sign-on/#change-it-over-the-rest-api) with changes (25.10.0); [tokens on behalf of a user](../../guides/services/), `api/certificates`, `api/ssl` and `whoami` (25.4.0); [`api/allowlist`](../../guides/users-and-roles/#answer-only-some-requests) (25.10.0); [`api/nodesdn`](../../guides/clustering/#name-the-nodes) (33.1.0); `DELETE api/cache`; `GET`, `POST` and `PUT api/cache`, `api/migrate` and `api/validate`, which [do nothing and say so](../../guides/users-and-roles/#requests-of-older-tools), and which OpenSearch 3.10 has dropped (vNEXT). See [Users and roles](../../guides/users-and-roles/) and [Audit logs](../../guides/audit-logs/) |
