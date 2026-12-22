---
title: OpenSearch compatibility
description: Which OpenSearch APIs Edgewit implements, and the few places where it differs on purpose.
---

Edgewit follows the [OpenSearch 3.10.1 documentation](https://docs.opensearch.org/latest/api-reference/) for every
endpoint it implements: request format, response fields, status codes and error `type` values. `GET /` reports
`3.10.1` with `distribution: "opensearch"`, because clients such as Grafana's OpenSearch data source pick their query
format from it.

CI runs each compatibility test against a real OpenSearch 3.10.1 and against the Edgewit image, on amd64 and arm64. A
test that fails on OpenSearch is a wrong test. A version in parentheses is the release that added something.

## Endpoints

| Method and path | OpenSearch API |
|---|---|
| `GET /`, `HEAD /` | Cluster info, with the configured `cluster.name` and `node.name` |
| `GET /_cluster/health` | Cluster health: `green`; `yellow` while a replica is unassigned; `red` while recovering or while a primary is unassigned. `wait_for_*` parameters |
| `GET`, `PUT /_cluster/settings` | Cluster settings (a common subset, validated and kept) |
| `POST`, `DELETE /_cluster/voting_config_exclusions` | Voting configuration exclusions, in a cluster |
| `GET /_nodes[/{node_id}][/{metric}]` | Nodes info: `settings`, `http`, `plugins` |
| `GET /_nodes[/{node_id}]/stats[/{metric}[/{index_metric}]]` | Nodes stats: `indices`, `os`, `process`, `fs`; the JVM, thread pool and transport metrics are left out |
| `GET /_prometheus/metrics` | The Prometheus exporter plugin's metrics, under its names and labels: cluster and index health, node and index statistics, process, OS and file system |
| `GET /_cluster/health/{index}`, `level=indices` | Health of some indices, and per index |
| `GET /_cluster/pending_tasks` | The cluster manager's task queue |
| `GET /_remote/info` | Remote clusters set in `cluster.remote.<alias>.*` (`seeds`, `mode`, `proxy_address`, `skip_unavailable`) and whether each answers; a remote is another Edgewit cluster, reached at its transport (3.45.0) |
| `_plugins/_replication/{index}/_start`, `_pause`, `_resume`, `_stop`, `_status` | Cross-cluster replication in a cluster: a read-only follower index replays its leader on a remote cluster, with the plugin's states, block and errors. Leaders of any size (3.45.0) |
| `_plugins/_replication/_autofollow`, `autofollow_stats` | Auto-follow rules in a cluster: a follower for every leader index a pattern matches, named by `follower_index_pattern`, with the plugin's validation and stats. A rule's `settings` is not applied (3.45.0) |
| `_plugins/_replication/follower_stats`, `leader_stats` | The plugin's replication stats: followers by state and their counts on the cluster manager, leader counts summed over every node. Counted in memory; translog and throttle counts are 0 (3.45.0) |
| `alias:index` in `_search`, `_count` and `_msearch` | Cross-cluster search in a cluster: remote hits named `alias:index`, `_clusters`, `skip_unavailable`, and the remote's own roles checked; reduced as `ccs_minimize_roundtrips=false`. Not with `collapse`, `top_hits`, `filters`, scroll or point in time (3.45.0; `_count` and `_msearch` 3.47.0) |
| `GET`, `POST /_cluster/allocation/explain` | Why a shard copy is unassigned or stays where it is, with the deciders that say no (`same_shard`, `filter`, `disk_threshold`, `awareness`, ...) |
| `POST /_cluster/reroute` | `move`, `cancel`, `allocate_replica`, `allocate_stale_primary` and `allocate_empty_primary`, with `dry_run` and `explain` |
| `GET /_recovery`, `GET /{index}/_recovery` | How each shard copy recovered: from its own files, copied whole, or caught up with the operations it missed |
| `GET /_resolve/index/{name}` | The indices and aliases a list of names and patterns resolves to |
| `GET /_cluster/state[/{metric}[/{index}]]` | Cluster state: nodes, metadata, templates, routing table, blocks |
| `GET /_cat/indices`, `/_cat/health`, `/_cat/nodes`, `/_cat/shards`, `/_cat/count`, `/_cat/aliases`, `/_cat/master`, `/_cat/cluster_manager`, `/_cat/pending_tasks`, `/_cat/thread_pool`, `/_cat/allocation`, `/_cat/repositories`, `/_cat/snapshots/{repository}`, `/_cat/segments`, `/_cat/recovery`, `/_cat/templates`, `/_cat/plugins` | `_cat` APIs, as text or `?format=json`, with `v` and `h` |
| `GET /_tasks`, `GET /_tasks/{task_id}`, `POST /_tasks[/{task_id}]/_cancel` | Follow and cancel `_reindex`, `_delete_by_query` and `_update_by_query`, which `wait_for_completion=false` runs in the background, in a cluster as a parent task with a child on every data node (3.45.0); results are kept in memory, not in a `.tasks` index |
| `PUT`, `GET`, `HEAD`, `DELETE /{index}` | Create, get, check and delete indices |
| `POST /{index}/_close`, `POST /{index}/_open` | Close and open indices |
| `POST [/{index}]/_flush`, `/_forcemerge`, `/_cache/clear` | Flush (a commit), force merge to `max_num_segments`, clear cache (Edgewit keeps none) |
| `PUT`, `GET /{index}/_mapping` | Add fields; get mappings |
| `PUT`, `GET /{index}/_settings`, `GET /{index}/_settings/{name}` | Get and change index settings, with `flat_settings` |
| `GET`, `POST /_plugins/_sql` | SQL `SELECT` of fields, `*`, expressions (arithmetic, string, number and condition functions) or aggregates (`count`, `sum`, `avg`, `min`, `max`) with `WHERE`, `GROUP BY`, `HAVING`, `ORDER BY`, `LIMIT` and `OFFSET`; `SHOW TABLES` and `DESCRIBE`; answered in `jdbc`, `csv` or `raw`, and paged with `fetch_size` and a cursor |
| `POST /_plugins/_sql/close` | Frees a cursor that `fetch_size` opened |
| `POST /_plugins/_ppl` | PPL `source=` with `where`, `fields`, `sort`, `head`, `rename`, `stats ... by`, `eval`, `dedup`, `top` and `rare`, answered in `jdbc`, `csv` or `raw` |
| `GET`, `POST [/{index}]/_validate/query` | Whether a query is valid; with `explain`, each index's query as Lucene shows it, without the `dls` filter of the user's roles (3.55.0). In a cluster too, on the shards' nodes (3.45.0) |
| `GET`, `POST /{index}/_explain/{id}` | Whether a document matches, and the explanation of its score (BM25 for text queries). In a cluster too, on the document's node (3.45.0) |
| `GET`, `POST [/{index}]/_analyze` | The tokens of a text: the built-in analyzers, a field's analyzer, or a `tokenizer` with `filter`s, with offsets, types, positions and `explain` |
| `GET`, `POST [/{index}]/_field_caps` | Field capabilities: type, `searchable` and `aggregatable` per field, with `fields` patterns, `include_unmapped` and `ignore_unavailable` |
| `GET /_stats`, `GET /{index}/_stats[/{metric}]` | Index statistics |
| `POST /_aliases`, `PUT`, `POST`, `DELETE /{index}/_alias/{name}`, `GET /_alias[/{name}]` | Aliases, filtered aliases and write indices |
| `PUT`, `POST`, `GET`, `HEAD`, `DELETE /_index_template/{name}` | Composable index templates, with `composed_of` |
| `PUT`, `POST`, `GET`, `HEAD`, `DELETE /_component_template/{name}` | Component templates |
| `PUT`, `GET`, `DELETE /_data_stream/{name}`, `GET /_data_stream` | Data streams: created here or by the first write to a name whose template has `data_stream`, over hidden indices `.ds-<name>-000001` (6.1.0) |
| `GET /_data_stream[/{name}]/_stats` | Backing indices, bytes and the latest timestamp of each stream (6.1.0) |
| `POST /{alias}/_rollover[/{new_index}]`, `POST /{stream}/_rollover` | Rollover of an alias, or of a data stream (6.1.0), with conditions |
| `PUT`, `POST /{index}/_doc/{id}`, `POST /{index}/_doc` | Index a document |
| `PUT`, `POST /{index}/_create/{id}` | Create only; `409` if it exists |
| `GET`, `HEAD`, `DELETE /{index}/_doc/{id}` | Get (real-time), check and delete a document |
| `GET`, `POST [/{index}]/_mget` | Multi-get |
| `POST /{index}/_update/{id}` | Partial update: `doc`, `upsert`, `doc_as_upsert`, `detect_noop`, `retry_on_conflict`, `if_seq_no` and `if_primary_term` (3.50.0) |
| `POST /{index}/_delete_by_query` | Delete by query |
| `POST /{index}/_update_by_query` | Update by query, without a script: each match is indexed again with its current source |
| `POST /_reindex` | Reindex within the cluster, without a script: `source` with `query` and `size`, `dest` with `op_type`, `max_docs`, `conflicts` |
| `PUT`, `POST`, `GET`, `DELETE /_snapshot/{repository}`, `GET /_snapshot` | Snapshot repositories of type `fs` (under `path.repo`), `s3` (Amazon S3 or a store that speaks its API, such as MinIO), `azure` and `gcs`; credentials come from environment variables, never from repository settings |
| `POST /_snapshot/{repository}/_verify`, `POST /_snapshot/{repository}/_cleanup` | Check that every node can use the repository; remove data no snapshot needs |
| `PUT`, `POST`, `GET`, `DELETE /_snapshot/{repository}/{snapshot}` | Take (incremental, in the background with `wait_for_completion=false`, with `metadata` and the global state), list and delete snapshots |
| `GET /_snapshot[/{repository}[/{snapshot}]]/_status`, `PUT /_snapshot/{repository}/{snapshot}/_clone/{target}` | Snapshot status per shard; clone some of a snapshot's indices |
| `POST /_snapshot/{repository}/{snapshot}/_restore` | Restore, with `indices`, `rename_pattern`, `rename_replacement`, `include_aliases`, `include_global_state`, `index_settings` and `ignore_index_settings` |
| `POST /_bulk`, `POST /{index}/_bulk` | `index`, `create`, `update` and `delete` actions, each with its own `if_seq_no` and `if_primary_term` (3.50.0) |
| `GET`, `POST [/{index}]/_search` | Search, with `q` (a `query_string` that replaces the body's query, with `df` and `default_operator`), `preference` (`_shards:…`, and in a cluster `_primary`, `_replica`, `_local`, `_only_nodes:…`, custom strings, ...) and `search_type=dfs_query_then_fetch` |
| `GET`, `POST [/{index}]/_count` | Count, with `q` |
| `?scroll=` on `_search`, `GET`, `POST`, `DELETE /_search/scroll` | Scroll: pages over the index as it was when the scroll opened, with an exact total (5.2.0) and `slice` for parallel reads (3.45.0); in a cluster too, continued or freed through any node (3.45.0) |
| `POST /{index}/_search/point_in_time`, `GET`, `DELETE /_search/point_in_time/_all`, `DELETE /_search/point_in_time` | Point in time; search it with `pit` in a `/_search` body. In a cluster too, used or freed through any node (3.45.0) |
| `GET`, `POST [/{index}]/_msearch` | Multi-search |
| `POST /_refresh`, `POST /{index}/_refresh` | Refresh |
| `PUT`, `GET`, `DELETE /_ingest/pipeline/{id}`, `GET /_ingest/pipeline`, `GET`, `POST /_ingest/pipeline[/{id}]/_simulate`, `GET /_ingest/processor/grok` | Ingest pipelines, with `?pipeline=` on writes and `_bulk`, `dest.pipeline` in `_reindex`, `index.default_pipeline` and `index.final_pipeline`. See [Ingest pipelines](../../guides/ingestion/#ingest-pipelines) |
| `/_plugins/_rollup/jobs/…` | Index rollups |
| `/_plugins/_ism/…` | Index State Management: `rollover`, `delete` and `snapshot` actions |
| `/_plugins/_sm/policies/…` | Snapshot management policies: snapshots on a cron schedule or interval, deleted by `max_age`, `max_count` and `min_count` |
| `/_plugins/<name>/…` | Forwarded to a [sidecar plugin](../../guides/plugins/) configured under that name |
| `/_plugins/_security/…` | Security plugin: `authinfo`, `health`, `dashboardsinfo`, `api/account`, `api/permissionsinfo`; users, roles, role mappings, action groups and tenants with `GET`, `PUT`, `PATCH` and `DELETE`; `api/apitokens`; `api/audit`; `GET api/tenancy/config`. See [Users and roles](../../guides/users-and-roles/) and [Audit logs](../../guides/audit-logs/) |

Index paths take comma lists, `*` wildcards and `_all`, as in OpenSearch. The full, generated list with parameters
is in the [API reference](../../api/).

Edgewit adds a few endpoints of its own under `/_edgewit/`, a prefix OpenSearch never uses: the OpenAPI document
(`/_edgewit/openapi.json`), the API reference (`/_edgewit/docs`), the change feed
(`GET /_edgewit/{index}/_changes`, see [Following an index](../../guides/change-feed/)), and the rules that copy an
index to an OpenSearch cluster (`/_edgewit/_forward`, 6.1.0, see
[Forwarding to OpenSearch](../../guides/forwarding/)).

## Shards and the cluster

An index has `number_of_shards` from 1 to 1024. Documents go to the shard OpenSearch's routing puts them on (murmur3
of the `_id`, or of a custom `routing` value, 3.45.0), so `_cat/shards` and `preference=_shards:…` match OpenSearch. On one node, replicas are stored and
reported unassigned, so an index with replicas is `yellow`, as on a one-node OpenSearch. In a cluster, primaries and
replicas are spread over the data nodes, an in-sync replica takes over from a lost primary, and every node answers the
whole API; see [Running a cluster](../../guides/clustering/). A node that leaves keeps its replicas for
`index.unassigned.node_left.delayed_timeout`, and a replica that falls behind gets only the operations it missed, after
a failover too (5.2.0).
With `index.replication.type: SEGMENT`, replicas copy their primary's segments instead of indexing (3.46.0); the
segment replication stats APIs are not there yet.
Allocation follows OpenSearch's disk watermarks, allocation filters and awareness attributes. A node that starts with a single node's data brings it
into the cluster it joins. `cluster.name`,
`node.name`, `node.roles`, `node.attr.*`, `discovery.*`, `cluster.initial_cluster_manager_nodes`, `transport.*` and
`path.repo` are read under OpenSearch's names, from the config file
or the OpenSearch Docker image's environment variables.

## Field types

`keyword`, `text`, `long`, `integer`, `short`, `byte`, `double`, `float`, `boolean`, `date` (with the built-in
formats `strict_date_optional_time`, `date_optional_time`, `strict_date_time`, `epoch_millis` and `epoch_second`, and
Java patterns such as `yyyy/MM/dd HH:mm:ss Z` or `dd.MM.yyyy[ HH:mm]`, joined with `||`), `ip`
(IPv4 and IPv6), `geo_point` (every OpenSearch input form), and `object`, flattened to dotted paths. `text` fields may have sub-fields, such as a `keyword` under `request.raw`.

## Queries

- **Structured:** `match_all`, `term`, `terms`, `range` (`gt`, `gte`, `lt`, `lte`, date math such as `now-7d`,
  `format`), `exists`, `ids` and `bool` (`must`, `should`, `must_not`, `filter`). CIDR blocks in `term` on `ip` fields.
- **Compound:** `constant_score`, and [`nested`](../../guides/mappings/#lists-of-objects) with `score_mode` and `inner_hits`.
- **Geo:** `geo_bounding_box` and `geo_distance` on `geo_point` fields.
- **Full text:** `match`, `match_phrase`, `multi_match`, `match_bool_prefix` (3.55.0), `prefix`, `wildcard`, `regexp` (Lucene's syntax and flags) and `fuzzy` (Lucene's edit distance), BM25-scored as OpenSearch scores
  them, `simple_query_string`, `match_phrase_prefix`, with the `standard`, `simple`, `whitespace`, `keyword` and `stop` analyzers, and those of 30 languages (see
  [Mappings](../../guides/mappings/#searching-in-your-language)). `fuzziness`, `prefix_length`,
  `max_expansions` and `fuzzy_transpositions` find misspelled words in `match`, `multi_match` and `match_bool_prefix` (3.55.0).
- **Query string:** `query_string` and the `q` URL parameter, in Lucene's syntax: `field:value`, `"phrases"~2`,
  `(groups)`, `AND`/`OR`/`NOT`, `+`/`-`, `[1 TO 5]`, `>=10`, `_exists_:field`, `fox*`, `/fo[xy]+/`, `quikc~`, `^boosts`.
  Free text over every field is lenient, as in OpenSearch: a word a number or date field cannot hold matches nothing
  there instead of failing the search (3.46.0). Neighbouring words are one text for each field: `city:(new york)` finds
  the `keyword` value `new york` (5.2.0).
- **Paging and sorting:** `from`/`size`, `sort` by field, `_doc` or `_score`, `search_after`, `_source` filtering,
  `fields` and `docvalue_fields` (with a date `format`), `track_total_hits` and `collapse` with `inner_hits` (in a cluster too, across nodes, 3.45.0).

## Aggregations

Bucket: `terms`, `histogram`, `date_histogram` (with `fixed_interval`, `calendar_interval` or the older
`interval`), `range`, `date_range`, `filters`, `composite` (`terms`, `histogram` and `date_histogram` sources, paged
with `after`), `multi_terms`, `nested` and `reverse_nested` (5.0.0; without `top_hits`, `filters`, `composite` or
`multi_terms` inside). Metric: `avg`, `min`, `max`, `sum`, `stats`, `extended_stats`, `value_count`,
`percentiles`, `cardinality` (with `precision_threshold`), `top_hits`. `top_hits` and `filters` work in a cluster
too, across nodes (3.45.0). Pipeline: `derivative` (with `unit`),
`cumulative_sum`, `moving_avg` (`simple`, `linear` and `ewma` models), `moving_fn` and `bucket_script`. Buckets can
hold sub-aggregations, and buckets inside buckets, `composite` and `multi_terms` are
[several times faster](../benchmarks/#nested-buckets) since 5.0.0. A response returns at most `search.max_buckets` buckets (65,535), all levels together, as in
OpenSearch (3.48.0), with the same error around the 503 (3.54.0).

That is everything [Grafana's OpenSearch data source](../../guides/clients/#grafana) sends for dashboards, Explore
and alerting, and everything [OpenSearch Dashboards](../../guides/clients/#opensearch-dashboards) sends for
Discover, visualizations, TSVB, Timeline and dashboards.

## Exact counts

OpenSearch estimates `terms` counts to save work across shards and search slices: each shard (and, with concurrent
segment search, each slice of a shard) returns only its top `shard_size` terms, so a bucket can miss documents and
reports `doc_count_error_upper_bound`. How many slices a search uses depends on the machine's CPU cores, so the same
search can return different counts on different machines.

Edgewit counts `terms` exactly instead. Buckets count every matching document on every shard, so
`doc_count_error_upper_bound` is always 0, and the answer does not depend on shards, slices or the machine. On data
small enough for OpenSearch to be exact too, the answers are the same, and CI checks that against OpenSearch.

`cardinality` works as in OpenSearch: exact up to its `precision_threshold` (3000 by default; exactly up to 3072
distinct values, where OpenSearch switches), and estimated past it from a sketch of a fixed size, 16 KiB per bucket
by default, so memory stops growing with the number of distinct values. Raise `precision_threshold` (up to 40000)
for exact counts of more values. Past the threshold Edgewit's estimate is within the same error as OpenSearch's,
about 0.8% by default, but not the same number.

## Documented differences

Each of these is a deliberate choice, and each answers with OpenSearch's own error shape when it refuses something.

| Area | OpenSearch | Edgewit |
|---|---|---|
| `dynamic: true` | maps new fields; `date_detection`, `dynamic_date_formats`, `numeric_detection` and dynamic templates tune it | maps new fields with the same types, on one node and in a cluster, and reads `date_detection`, `dynamic_date_formats`, `numeric_detection` and dynamic templates as OpenSearch does, `strict_allow_templates` and `false_allow_templates` included (see [Mappings](../../guides/mappings/)) |
| `nested` fields | each object a hidden document; `nested` queries match within one object | the same documents, `score_mode` and `inner_hits` (5.0.0), with the objects read from `_source`, so a query that most documents may match is slower; on a shard of more than 10,000 documents text scores count documents, not objects; outside a `nested` query, fields of the objects match their document |
| `index: false`, `doc_values: false`, `ignore_above` | a field with `index: false` is searched through its doc values, and not at all without those; `doc_values: false` refuses sorts and aggregations; `ignore_above` skips long values | the same, errors included (3.52.1), in every index created from 3.52.1 on; an older index keeps every value searchable until you reindex it (see [Mappings](../../guides/mappings/#fields-you-do-not-search)). `store` and `norms` are kept and shown and change nothing |
| Language analyzers | 35 languages, most of them tuned with `stopwords` and `stem_exclusion` | `english` and `finnish` (3.54.0), `danish`, `dutch`, `hungarian`, `irish`, `norwegian`, `romanian`, `russian` and `turkish` (3.57.0), `armenian`, `basque`, `catalan`, `estonian` and `lithuanian` (3.58.0), `french`, `german`, `italian`, `portuguese`, `spanish` and `swedish` (4.0.0), and `arabic`, `bengali`, `bulgarian`, `czech`, `hindi`, `indonesian`, `latvian`, `persian` and `sorani` (4.1.0), with OpenSearch's own stop words. CI compares over 6,000 words of each with OpenSearch 3.10.1: every token, offset and position is the same. In a Turkish field, a pattern with a capital `I` finds the document, but the highlight does not mark it. OpenSearch splits a word at an Armenian hyphen (`֊`); Edgewit keeps it whole, with the `standard` analyzer too. A vowel sign with no letter before it is a token in Edgewit only. The others, `stopwords` and `stem_exclusion` are refused with a 400 |
| Highlighting | the `unified` highlighter cuts fragments at sentences | marks the same words of a `text` value and a `keyword` value as a whole (6.0.1), cuts fragments at word boundaries, and marks the words of a phrase wherever they stand; a value shorter than `fragment_size` is one fragment, as in OpenSearch |
| `explain` in a search body | an `_explanation` in each hit | accepted, and changes nothing; ask `_explain` for one document |
| `script_fields` | Painless | only an empty `script_fields` is accepted |
| Replicas | assigned to other nodes, searched like primaries | on one node: stored and reported unassigned (`yellow`). In a cluster: assigned, written synchronously and searched like primaries (round robin, no adaptive replica selection) |
| Shard balance | rebalanced by count, shard size, disk and awareness | rebalanced by copy count, one move at a time; disk watermarks, allocation filters and awareness decide where copies may go, but shard sizes are not weighed; no `total_shards_per_node` |
| Transport | OpenSearch's binary protocol on 9300 | HTTP on 9300, mutual TLS with `transport.tls.*`; nodes talk only to Edgewit nodes |
| Reindex destination | created with dynamic mappings | created with its template and the first source index's mappings |
| Snapshots | incremental copies of Lucene segment files; restored documents keep their versions | incremental copies of the documents in chunks shared between snapshots, restored through indexing, so `_version` starts again at 1; OpenSearch's snapshots cannot be restored into Edgewit, nor Edgewit's into OpenSearch; ISM policies and rollup jobs are not part of the global state; repository credentials come from environment variables, not from client settings or a keystore; in a cluster an `fs` repository must be a directory every node sees at the same path |
| Routing | `_id` or a custom `routing` value | the same, with `_routing.required` (3.45.0); `routing` on `_delete_by_query`, `_update_by_query` and point in time, `routing_partition_size` and queries on `_routing` are not supported yet |
| Cluster settings | change the cluster's behavior | a [common subset](../../guides/configuration/#cluster-settings) works, `cluster.blocks.*`, `action.destructive_requires_name`, `cluster.max_shards_per_node` and the two `cluster.routing.*.enable` settings since 6.0.0; any other is refused, `indices.recovery.max_bytes_per_sec` too. In a cluster, transient settings outlive a restart of all nodes; a restore past the shard limit there answers `i_o_exception`; and `POST /_aliases` on a read-only cluster answers without the indices' names |
| Hidden indices | `index.hidden` makes wildcards skip an index; `expand_wildcards` picks open, closed and hidden indices | the same (3.56.0), except that `closed`, `hidden` or `none` without `open` match what `open` does |
| Index settings without effect | `index.codec`, `index.translog.durability`, `index.translog.sync_interval`, `index.number_of_routing_shards`, `index.priority` and `index.append_only.enabled` tune storage and recovery | accepted, checked and shown, but change nothing: every write is synced before it is acknowledged, whatever `translog.durability` says; `append_only.enabled: true` is refused (3.49.0) |
| Query size | at most 1024 clauses (`indices.query.bool.max_clause_count`) in one `bool` and in the whole query, and 65,536 values in one `terms` (`index.max_terms_count`) | the same limits, settings and errors (3.47.0), counted over the whole query (3.54.0); clauses that OpenSearch drops because of a shard's values count, and the last word of a `match_phrase_prefix` counts as one instead of as the terms it expands to |
| `fuzziness` | each word finds the terms near it, scored with the largest document frequency among them | the same terms and scores (3.55.0); a term that two words of one query find at different distances scores with each word's own frequency, where OpenSearch's choice changes when it restarts; `fuzzy_rewrite` has no `scoring_boolean`, `top_terms_N` or `top_terms_boost_N` |
| Regular expressions | at most 1000 characters (`index.max_regex_length`) in a `regexp` query, a `query_string` and the `include` and `exclude` of a `terms` aggregation | the same limit, setting and error in `regexp` and `query_string` (3.51.0); `terms` has no `include` or `exclude` |
| Mapping limits | 1000 fields, 20 levels, 50 `nested` fields, 10,000 `nested` objects per document (`index.mapping.*.limit`) | the same limits, settings and errors (3.52.0); an index from an older release that is over a limit keeps working and refuses only new fields; restored indices and followers get limits that fit them; no `ignore_dynamic_beyond_limit` |
| `include_defaults` in `GET _settings` | every index setting with its default | the settings Edgewit has (3.51.0) |
| Memory of writes | indexing pressure: document writes in flight past `indexing_pressure.memory.limit`, 10% of the JVM heap, get a 429 `rejected_execution_exception` | the same setting, default, error and `_nodes/stats/indexing_pressure`: 10% of the node's memory, or of its container's limit. The body's bytes count. In a cluster the node that holds the primary counts and refuses too, per item of a `_bulk` (5.1.0); what replicas write is neither counted nor refused (3.58.0) |
| Many searches at once | `thread_pool.search.size` searches of a shard run, `thread_pool.search.queue_size` more wait, and further ones are refused: a 429 `search_phase_execution_exception` when every shard refuses, else a 200 with failed shards | the same settings, defaults, error and `_nodes/stats/thread_pool`, for `search` only. A search counts once, whatever its shards, and is refused whole. A new queue size takes effect at once, not after a restart. `cluster.thread_pool.search.size` is not recognized. In a cluster, what other nodes ask for waits but is not refused (4.1.0) |
| Memory of a search | circuit breakers: a search that would keep too much fails with a 429 `circuit_breaking_exception` (`indices.breaker.request.limit`, 60% of the JVM heap) | the `request` breaker only, with the same setting, error and `_nodes/stats/breaker`: 60% of the node's memory, or of its container's limit; sizes are estimates (3.48.0) |
| No cluster manager | requests wait for one up to `cluster_manager_timeout` (30 seconds), then fail with a 503 `cluster_manager_not_discovered_exception` | the same wait and error for changes (3.52.0); `_cluster/health`, `_cat` and other reads of the cluster state answer at once with what the node knows; changes through the security API do not wait; a write that adds a new field does not wait either and fails with a 503 `cluster_block_exception`, so clients send it again (4.1.0, a 400 before) |
| Time of a search | stops at `timeout` or `search.default_search_timeout` and answers what it found with `"timed_out": true`; is cancelled when the client leaves | the same (3.53.0), with an exact clock instead of one that moves about every 200 ms; a pattern that expands for too long also answers `"timed_out": true`, not a 500; the default does not apply to `_count`, whose answer cannot say that it is partial |
| Write to a missing index | creates it, as `action.auto_create_index` allows | the same, with the same template, setting and errors (4.0.0); in a cluster a write that is refused as a whole may leave an empty index, and only a persistent setting applies on every node |
| Going back to an older release | refuses to start: "cannot downgrade a node from version [X] to version [Y]"; `opensearch-node override-version` overrides it | the same refusal, for any newer version (6.1.0); overridden by [editing `node.json`](../../guides/upgrading-a-cluster/#going-back) |
| Data streams | `op_type` in a `_bulk` action line; `_data_stream_timestamp` in a mapping | the same answers and errors (6.1.0), without these two; under `cluster.blocks.read_only`, `GET /_data_stream` answers where OpenSearch refuses it; a cluster refuses streams until every node runs a release that has them |
| Conditional writes | `if_seq_no` and `if_primary_term`; a document keeps the primary term of its last write | the same parameters and errors (3.50.0); a document shows its shard's present primary term, so a condition read before a failover or a move of the primary conflicts once: read the document again |
| `retry_on_conflict` | an update that lost a race is tried again | accepted (3.50.0); a document's updates run one after the other, so an update never loses a race |
| Failed `_bulk` | refuses all of it | keeps the batches written before the failure (a batch is 1000 operations or 4 MiB), because bodies are streamed |
| `cardinality` past `precision_threshold` | HyperLogLog++ with bias tables | a sketch of the same size read with Ertl's estimator: the same accuracy, a slightly different number |
| `terms` across indices or shards | may report a count error bound | exact counts, `doc_count_error_upper_bound` is always 0 |
| Errors | include `caused_by` from the JVM parser | leave `caused_by` out, except for a setting that is not a number and a few others; malformed JSON gets Edgewit's own message |
| Unknown route or method | a plain string error | the structured error shape, with OpenSearch's wording in `reason` |
| Filtered `_source` | keys in document order | keys sorted |
| `query_string` | Lucene's classic syntax, regular expressions and fuzzy terms included | the same syntax, `/regex/` and `term~` included; the same documents match, scores can differ where Lucene rewrites a query differently |
| `GET /_prometheus/metrics` | the exporter plugin's every gauge, the whole cluster's index statistics | the gauges Edgewit has figures for (no JVM, thread pool or cache gauges); index statistics of the shards on the scraped node; the plugin's settings are not read |
| `_cat` text tables | numbers right-aligned | every column left-aligned; JVM gauges in `_cat/nodes` are `-` |
| Scripts in `moving_fn` and `bucket_script` | Painless | arithmetic only: numbers, `params.name`, `+ - * / %`, parentheses and `MovingFunctions` on `values`, every number a double; anything else is a 400 |
| `filters` aggregation | one pass over the documents | one search per bucket, so a few filters are cheap and hundreds are slow; works across the nodes of a cluster, but not in a point in time search in a cluster nor in a search across clusters |
| `fields` | shows unmapped fields with `include_unmapped`; `format` on numbers | mapped fields only; a `format` on a field that is not a date is a 400 |
| `_field_caps` | `index_filter` in the body | no `index_filter` (a body is a 400) |
| `_cluster/allocation/explain`, `_cluster/reroute` | allocation ids, shard sizes, `retry_failed` | no `store` or `allocation_id` in explain, shard sizes count as 0, `retry_failed` does nothing |
| Ingest pipelines | every processor, `script` and `if` | 31 processors without scripts, `grok` and `dissect` included; `script`, `if` and the others (such as `geoip` and `user_agent`) are a 400; in a cluster a pipeline may not change `_index` or `_id`, so `date_index_name` does not run there; a `_routing` it sets is ignored; grok runs on `fancy-regex`, so rare Oniguruma syntax may match differently |

## Not supported yet

Each of these gets an error (400, or 403 where noted), never a different answer. The [roadmap](../../project/roadmap/)
says what comes next.

| Area | Missing |
|---|---|
| Queries | `match_none`, `boosting`, `dis_max`, `function_score`, `script_score`, `terms_set`, `more_like_this`, `intervals`, `span_*`, `geo_polygon`, `geo_shape`, k-NN and neural queries; `multi_match` types `cross_fields`, `phrase_prefix` and `bool_prefix`; a scoring `rewrite` |
| Search body | `post_filter`, `rescore`, `suggest`, `min_score`, `terminate_after`, `indices_boost`, `profile`, `ext` |
| Bucket aggregations | `filter`, `global`, `missing`, `ip_range`, `geohash_grid`, `significant_terms`, `rare_terms`, `sampler`, `adjacency_matrix`, `auto_date_histogram`, `variable_width_histogram`; `include` and `exclude` in `terms` |
| Metric and pipeline aggregations | `percentile_ranks`, `weighted_avg`, `median_absolute_deviation`, `geo_bounds`, `scripted_metric`; `bucket_sort`, `bucket_selector`, `serial_diff`, `min_bucket`, `max_bucket`, `avg_bucket`, `sum_bucket`, `stats_bucket` |
| Field types | `geo_shape`, `flat_object`, `scaled_float`, `half_float`, `unsigned_long`, `date_nanos`, `binary`, `alias`, `match_only_text`, `wildcard`, `knn_vector` |
| Analysis | custom analyzers, normalizers, char filters, 5 of the 35 language analyzers |
| Index APIs | legacy `_template`, `_shrink`, `_split`, `_clone`, `_segments`, `_search_shards`, `_termvectors`, `/{index}/_source/{id}` |
| Cluster APIs | `_cluster/stats`, `level=shards` in health, `_cat/fielddata`, `_cat/nodeattrs` |
| Scripts | Painless everywhere, `_scripts`, search templates; `moving_fn` and `bucket_script` take arithmetic |
| Copying data | `_reindex` from a remote; repositories other than `fs`, `s3`, `azure` and `gcs`; searchable snapshots |
| ISM | actions other than `rollover`, `delete` and `snapshot` |
| SQL and PPL | both in a cluster; date functions; expressions in `WHERE`, `GROUP BY` and `ORDER BY`; PPL commands not listed above |
| Security | LDAP, OIDC, SAML, JWT and client certificates; `api/securityconfig`, `allowlist`, `nodesdn`, `ssl`, `cache`; aggregations and sorts on a masked field (403); the `COMPLIANCE_EXTERNAL_CONFIG` event |
| Other plugins | alerting, notifications, anomaly detection, k-NN, ML Commons, transforms, asynchronous search |
