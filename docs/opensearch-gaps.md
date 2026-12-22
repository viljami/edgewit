# What Edgewit still lacks from OpenSearch

OpenSearch 3.10's REST API, mappings, queries and plugins against Edgewit 4.1. `docs/spec.md` stays the definition of
what Edgewit does; this page lists what it does not, so the next milestones can be chosen from it. Each gap answers with an
OpenSearch error (400, 403, 404 or 405) rather than a different behavior, as spec §1 requires. Exceptions are in "Accepted
without effect".

The groups below are ordered by how often edge workloads (log shippers, Grafana, OpenSearch Dashboards, scripts written
for OpenSearch) hit them. Each proposed milestone delivers something usable on its own.

## 1. Reading large results

Done: scroll and point in time (ADR 0034), in a cluster too (ADR 0094, ADR 0095), and `slice` (ADR 0096).

## 2. Ingest pipelines

Done in 3.3.0, milestone 1 (ADR 0042): the pipeline API, `_simulate`, `?pipeline=` on writes and `_bulk`,
`index.default_pipeline` and `index.final_pipeline`, and 23 processors that need no scripting. `script` and `if` are
refused. Done in 3.4.0, milestone 2 (ADR 0043): `grok` and `_ingest/processor/grok`, `dissect`, `kv`, `csv`,
`html_strip`, `date_index_name`, `fingerprint`, `community_id` and `dest.pipeline` in `_reindex`. Left: pipelines that
move a document in a cluster (so `date_index_name` there), and the processors that need shipped data (`geoip`,
`user_agent`).

## 3. Index operations

Done in 2.11 (ADR 0035): close and open, `_flush`, `_forcemerge`, `_cache/clear`, component templates and
`composed_of`, `_cat/{master,cluster_manager,pending_tasks,thread_pool,allocation,repositories,snapshots,segments,recovery}`,
`_cluster/state` and `_cluster/health/{index}` with `level=indices`. Still missing:

| Missing | Note |
|---|---|
| `POST /{index}/_shrink`, `_split`, `_clone` | Rare at the edge |
| Data streams (`PUT /_data_stream/{name}`, `op_type=create` routing) | Newer log shippers default to data streams |
| `GET /_cluster/stats`, `level=shards` in health | Monitoring (`_cluster/allocation/explain` and `_cluster/reroute` done in 3.20.0 and 3.21.0) |
| A `.tasks` index, tasks for requests other than by-query and reindex | The tasks API keeps the last 1000 results in memory (ADR 0041); in a cluster a request runs as a parent task with a child per data node (ADR 0098) |
| `GET /{index}/_termvectors`, `/_search_shards`, `/_segments`, `/_source/{id}`, `_cat/fielddata`, `_cat/nodeattrs`, legacy `_template`, `_rank_eval` | Occasional |
| `POST /_search/template`, `_render/template`, `_msearch/template` | Mustache templates |
| ISM actions other than `rollover`, `delete` and `snapshot` (`close`, `open`, `force_merge`, `read_only`, `replica_count`, `shrink`, `notification`) and the change-policy API | Follows the index operations above; `snapshot` done in 3.34.0 (ADR 0073) |

## 4. Mappings and queries

Done in 2.11 (ADR 0035): `ip` (term, CIDR, terms, range, sort, terms and cardinality aggregations), `geo_point`
(`geo_bounding_box`, `geo_distance`), and the `composite` and `date_range` aggregations; `multi_terms` in 2.12.
Still missing:

| Missing | Note |
|---|---|
| `geo_shape`, `flat_object`, `scaled_float`, `half_float`, `unsigned_long`, `date_nanos`, `binary`, `alias`, `match_only_text`, `wildcard`, `knn_vector` | |
| Date `format` names beyond the five built-ins, zone ids and localized offsets in patterns, `locale` | Java patterns are read since 3.35.0 (ADR 0075) |
| Custom analyzers, 5 of the 35 language analyzers, normalizers | Refused with a 400 today |
| Queries: `match_none`, `boosting`, `dis_max`, `terms_set`, `function_score`, `script_score`, `more_like_this`, `geo_shape`, `geo_polygon`, `span_*`, `intervals`, `distance_feature`, `rank_feature`, `hybrid`, `neural`, `knn` | |
| Aggregations: `filter`, `global`, `missing`, `significant_terms`, `rare_terms`, `auto_date_histogram`, `variable_width_histogram`, `ip_range`, `geo_*`, `children`, `sampler`, `diversified_sampler`, `percentile_ranks`, `median_absolute_deviation`, `weighted_avg`, `scripted_metric`, `adjacency_matrix`, `bucket_selector`, `bucket_sort`, `serial_diff`, `stats_bucket` family | `composite` with `missing_bucket` leaves documents without a value out |
| `routing` on `_delete_by_query`, `_update_by_query` and point in time, `dest.routing` other than `keep`, `routing_partition_size`, queries on `_routing` | Custom `routing` for documents, `_bulk`, `_mget` and searches is done (3.45.0, ADR 0097) |
| Search body: `post_filter`, `rescore`, `suggest`, `min_score`, `terminate_after`, `indices_boost`, `profile`, `ext` | Refused with a 400 |
| Painless and every `script` | A non-goal; a few `bucket_script` arithmetic forms are taken |

## 5. Other plugins

| Plugin | Endpoints | Edge relevance |
|---|---|---|
| More SQL and PPL functions; PPL's other commands | `_plugins/_sql` beyond `SELECT` with expression columns, `GROUP BY` and the catalog (ADR 0046, ADR 0047, ADR 0050), `_plugins/_ppl` beyond `where`, `fields`, `sort`, `head`, `rename`, `stats`, `eval`, `dedup`, `top` and `rare` (ADR 0048, ADR 0050), `_plugins/_query` | Dashboards' Query Workbench, PPL in Discover |
| Alerting and notifications | `_plugins/_alerting`, `_plugins/_notifications` | Grafana alerting already works against Edgewit |
| Anomaly detection, k-NN, neural search, ML Commons, learning to rank | | Heavy for a Pi |
| Segment replication stats | `_cat/segment_replication`, `_plugins/_segment_replication`, `cluster.indices.replication.strategy` | Segment replication itself is done (3.46.0, ADR 0100) |
| Observability, reporting, index transforms, async search | `_plugins/_transform`, `_plugins/_asynchronous_search` | Transforms overlap rollups |

## 6. Security (after M19)

M19 brings OpenSearch's users, roles, role mappings, action groups, permission checks and the security REST API
(ADR 0032). Still missing, each refused rather than ignored where a request names it:

| Missing | Note |
|---|---|
| Masked doc values | Field masking (3.45.0, ADR 0040) masks `_source`; aggregations, sorts, `collapse`, suggesters and scripts that would read a masked field's indexed values get a 403 |
| Document- and field-level security in `_reindex`, `_delete_by_query`, `_update_by_query` and point in time | Refused with a 403 for a restricted user; searches, gets, `_mget`, `_msearch`, counts and `_field_caps` apply them, in a cluster too (3.45.0, ADR 0040) |
| `plugins.security.dfm_empty_overrides_all`, `plugins.security.dls.write_blocked` | OpenSearch's defaults (`false`) only |
| Changing Dashboards multitenancy through the REST API | Tenants and saved objects per tenant are in (3.45.0, ADR 0091); `PUT api/tenancy/config` is refused, as the settings come from `security.dashboards.*`; `preferred_tenants` and `sign_in_options` are always empty |
| LDAP, Active Directory, OIDC, SAML, JWT, proxy and client-certificate authentication | Basic with internal users only |
| On-behalf-of tokens | API keys are in (3.45.0, ADR 0089), in a cluster too (3.45.0, ADR 0099) |
| `COMPLIANCE_EXTERNAL_CONFIG`, `resolve_bulk_requests`, and the data stream and `kafka` audit sinks | The audit log is in 3.41.0, watched document reads and writes (`COMPLIANCE_DOC_*`) in 3.44.0, security configuration and settings changes after it, and the `webhook` and `external_opensearch` sinks in 3.45.0 (ADR 0076) |
| `api/securityconfig`, `api/allowlist`, `api/nodesdn`, `api/ssl/*`, `api/cache`, `api/migrate`, `api/validate` | 404 like any unknown path |
| `do_not_fail_on_forbidden` | A wildcard that reaches a forbidden index refuses the whole request, as OpenSearch does by default |
| Searching a point in time with permissions on its own indices only | A `pit` search runs on `/_search` and needs `indices:data/read/search` on every index; OpenSearch checks the point in time's indices (ADR 0039) |
| `-index` exclusions in an index expression | Checked as a name, so they can refuse a request OpenSearch would allow, never the reverse |

## 7. Accepted without effect

These are validated, kept and shown, and change nothing. A client that relies on one gets no protection from it:

- Cluster settings: `action.destructive_requires_name`, `cluster.blocks.read_only`,
  `cluster.blocks.read_only_allow_delete`, `cluster.max_shards_per_node`, `cluster.routing.allocation.enable`,
  `cluster.routing.rebalance.enable`, `indices.recovery.max_bytes_per_sec`.
- Index settings: the ones of ADR 0104, such as `index.codec`.
- `explain: true` in a search body: hits have no `_explanation`. `_explain` answers for one document.

## 8. Order

The order of the open work is on the [roadmap](../site/src/content/docs/project/roadmap.md), and what each release brought
on the [releases page](../site/src/content/docs/project/releases.md).
