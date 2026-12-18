# What Edgewit still lacks from OpenSearch

A survey of OpenSearch 3.10's REST API, mappings, queries and plugins against Edgewit 2.9, made when users and roles
(M19, ADR 0031) were added. `docs/spec.md` stays the definition of what Edgewit does; this page lists what it does
not, so the next milestones can be chosen from it. Each gap already answers with an OpenSearch error (400, 404 or 405)
rather than a different behavior, as spec §1 requires.

The groups below are ordered by how often edge workloads (log shippers, Grafana, OpenSearch Dashboards, scripts written
for OpenSearch) hit them. Each proposed milestone delivers something usable on its own.

## 1. Reading large results: scroll and point in time

| Missing | Who needs it |
|---|---|
| `POST /_search?scroll=`, `POST /_search/scroll`, `DELETE /_search/scroll` | Exports, `elasticdump`, Logstash's OpenSearch input, older client helpers (`helpers.scan`) |
| `POST /{index}/_search/point_in_time`, `DELETE /_search/point_in_time`, `pit` in a search | Newer clients' deep paging, Dashboards' CSV export |
| `slice` in a search | Parallel exports |

`search_after` already pages without a snapshot. Proposed milestone: **scroll and PIT over a held tantivy searcher**,
with a keep-alive and a cap on open contexts so a Pi cannot be exhausted by forgotten scrolls.

## 2. Ingest pipelines

`PUT /_ingest/pipeline/{id}`, `?pipeline=` on writes and `_bulk`, `index.default_pipeline`, `_simulate`. Fluent Bit,
Vector and Beats can do the same work before sending, so this matters less at the edge than on a central cluster.
A first milestone could take the processors that need no scripting (`set`, `remove`, `rename`, `convert`, `date`,
`lowercase`, `split`, `grok` and `dissect`), refusing `script`.

## 3. Index operations

| Missing | Note |
|---|---|
| `POST /{index}/_close`, `_open` | Dashboards and ISM's `close` action |
| `POST /{index}/_forcemerge`, `_flush`, `_cache/clear` | Operators' habits; `_flush` maps to a commit |
| `POST /{index}/_shrink`, `_split`, `_clone` | Rare at the edge |
| `PUT|GET /_component_template`, `composed_of` | Many tool-made templates use component templates |
| Data streams (`PUT /_data_stream/{name}`, `op_type=create` routing) | Newer log shippers default to data streams |
| `GET /_cat/{segments,recovery,allocation,pending_tasks,thread_pool,master,cluster_manager,repositories,snapshots}` | Monitoring tools probe them |
| `GET /_cluster/state`, `_cluster/stats`, `_cluster/allocation/explain`, `_cluster/reroute` | Monitoring and Dashboards' index management page |
| `GET /_tasks`, `_tasks/{id}`, `wait_for_completion=false` | Long `_reindex` and `_delete_by_query` runs |
| `GET /_analyze` | Analyzer debugging |
| `GET /{index}/_validate/query`, `/_explain/{id}`, `/_termvectors`, `/_search_shards` | Occasional |
| `POST /_search/template`, `_render/template`, `_msearch/template` | Mustache templates |
| `GET /_cat/indices` health colors with closed indices | Follows close/open |
| ISM actions other than `rollover` and `delete` (`close`, `open`, `force_merge`, `read_only`, `replica_count`, `snapshot`, `shrink`, `notification`) and the change-policy API | Follows the index operations above |

## 4. Mappings and queries

| Missing | Note |
|---|---|
| `ip`, `geo_point`, `geo_shape`, `nested` as hidden documents, `flat_object`, `scaled_float`, `half_float`, `unsigned_long`, `date_nanos`, `binary`, `alias`, `match_only_text`, `wildcard`, `knn_vector` | `ip` and `geo_point` are the ones log and IoT data need first |
| Custom date `format` patterns | Only built-in names are accepted |
| Custom and language analyzers, normalizers, `fuzziness` | Refused with a 400 today |
| Queries: `fuzzy`, `regexp`, `terms_set`, `function_score`, `script_score`, `more_like_this`, `geo_*`, `span_*`, `intervals`, `distance_feature`, `rank_feature`, `hybrid`, `neural`, `knn` | |
| Aggregations: `composite`, `significant_terms`, `rare_terms`, `auto_date_histogram`, `variable_width_histogram`, `date_range`, `ip_range`, `geo_*`, `nested`, `reverse_nested`, `children`, `sampler`, `diversified_sampler`, `percentile_ranks`, `median_absolute_deviation`, `weighted_avg`, `scripted_metric`, `adjacency_matrix`, `bucket_selector`, `bucket_sort`, `serial_diff`, `stats_bucket` family, `multi_terms` | `composite` (Dashboards' paging, rollups) and `date_range` come up first |
| `routing` | Refused; `_id` always routes |
| Painless and every `script` | A non-goal; a few `bucket_script` arithmetic forms are taken |

## 5. Other plugins

| Plugin | Endpoints | Edge relevance |
|---|---|---|
| SQL and PPL | `_plugins/_sql`, `_plugins/_ppl`, `_plugins/_query` | Dashboards' Query Workbench, PPL in Discover |
| Alerting and notifications | `_plugins/_alerting`, `_plugins/_notifications` | Grafana alerting already works against Edgewit |
| Anomaly detection, k-NN, neural search, ML Commons, learning to rank | | Heavy for a Pi |
| Cross-cluster search and replication | | Edge to central forwarding is a later topic |
| Observability, reporting, index transforms, async search | `_plugins/_transform`, `_plugins/_asynchronous_search` | Transforms overlap rollups |

## 6. Security (after M19)

M19 brings OpenSearch's users, roles, role mappings, action groups, permission checks and the security REST API
(ADR 0031). Still missing, each refused rather than ignored where a request names it:

| Missing | Note |
|---|---|
| Document-level security (`dls`), field-level security (`fls`), `masked_fields` | Refused at load and in the API. Needs a query filter per request and `_source` filtering in every read path, `_mget` and highlighting included |
| Dashboards tenants | `tenant_permissions` are kept, grant nothing; no `securitytenant` header |
| LDAP, Active Directory, OIDC, SAML, JWT, proxy and client-certificate authentication | Basic with internal users only |
| API keys and on-behalf-of tokens | |
| Audit logging (`_plugins/_security/api/audit`) | Failed logins are logged at `warn`; nothing else |
| `api/securityconfig`, `api/allowlist`, `api/nodesdn`, `api/ssl/*`, `api/cache`, `api/tenants`, `api/migrate`, `api/validate` | 404 like any unknown path |
| The REST API changing a cluster's configuration | A cluster needs `security.source = "files"`; changes through the API would need the cluster state to carry the configuration |
| `do_not_fail_on_forbidden` | A wildcard that reaches a forbidden index refuses the whole request, as OpenSearch does by default |
| `-index` exclusions in an index expression | Checked as a name, so they can refuse a request OpenSearch would allow, never the reverse |
| Rate limiting of failed logins | At most two password checks run at once; there is no per-client lockout |

## 7. Proposed order

1. Scroll and point in time (§1).
2. Close and open, `_flush`, `_forcemerge`, component templates, the remaining `_cat` endpoints and `_cluster/state`
   (§3), which Dashboards' index management pages and monitoring tools use.
3. `ip` and `geo_point` fields with their queries and aggregations, and `composite` and `date_range` aggregations
   (§4).
4. Document- and field-level security, then tenants (§6).
5. Ingest pipelines without scripts (§2).
6. The tasks API, so long `_reindex` and `_delete_by_query` runs can be followed (§3).
7. SQL and PPL (§5), after a look at what Dashboards' Discover needs from PPL.
