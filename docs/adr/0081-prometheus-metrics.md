# 0081. Prometheus metrics

Status: accepted. Spec §5 (node and cluster APIs). Fifth milestone of "mappings that tune themselves, and more of
`query_string`".

## Context

Edge devices are watched by Prometheus far more often than by OpenSearch Dashboards. OpenSearch has no metrics
endpoint of its own: clusters install the Prometheus exporter plugin (Aiven-Open/prometheus-exporter-plugin-for-opensearch),
which serves `GET /_prometheus/metrics`, and the Grafana dashboards and alert rules people share are written against its
metric names and labels. Edgewit already has the figures in `_cluster/health`, `_nodes/stats` and `_stats`.

## Decision

- **The plugin's endpoint, names and labels.** `GET /_prometheus/metrics` answers Prometheus' text format 0.0.4
  (`text/plain; charset=UTF-8`), every metric a gauge under the plugin's default prefix `opensearch_`, with its help
  text and labels: `cluster` and `cluster_uuid` on cluster and index gauges, plus `node` and `nodeid` on node gauges,
  `index` and `context` (`primaries`, `total`) on index statistics, `type` on shard counts, `role`, and `path`, `mount`
  and `type` on data paths. Times are seconds, statuses 0 (green), 1 (yellow) and 2 (red), flags 1 or 0.
- **Only the figures Edgewit has.** Cluster health and shard counts, per-index health, replicas and shard counts,
  node roles, the `docs`, `store`, `indexing`, `search`, `suggest` and `refresh` statistics for the node and per
  index, `process`, `os` and `fs`, and `version_info`. A figure Edgewit does not keep (JVM, thread pools, transport,
  circuit breakers, merges, caches, translog) is left out rather than reported as 0, so a dashboard shows "no data"
  instead of a false zero.
- **Built from the existing answers.** The handler reads the same values `_cluster/health?level=indices`,
  `_nodes/stats` and `_stats` return and maps them through one table, so the endpoints cannot disagree.
- **As the plugin does by default** (`prometheus.nodes.filter: _local`), a node reports its own statistics. Its
  permission is the plugin's `cluster:monitor/prometheus/metrics`.

## Consequences

- The plugin's settings (`prometheus.metric_name.prefix`, `prometheus.indices`, `prometheus.shards`, index filters)
  are not read: the prefix is always `opensearch_`, per-index metrics are always on and per-shard metrics off.
- In a cluster, the `index_*` gauges count the shards the scraped node holds, as Edgewit's `_cat/indices` does; the
  plugin counts the whole cluster's.
- Metrics for the plugin's action filter (`opensearch_action_*`) and the cluster settings gauges are left out.
