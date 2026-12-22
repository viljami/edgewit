# 0101. Cross-cluster `_count` and `_msearch`

Status: accepted. Spec §3 (cross-cluster search). Builds on ADR 0086. Milestone C12 of the clustering plan, its rest.

## Context

ADR 0086 brought `alias:index` to `_search` and left `_count` and `_msearch` for later. OpenSearch runs both through
its search action: a `_count` is a search for no hits with an exact total, answered as `count` and `_shards` alone (no
`_clusters`), and each `_msearch` item is a search, whose answer has `_clusters` when it names a remote cluster.

## Decision

- **`_count` is a search of no hits.** In a cluster, a `_count` whose index expression names a remote cluster runs as
  the cross-cluster search of ADR 0086, with `size: 0`, `track_total_hits: true` and the count's `query`, and answers
  `count` (the exact total) and `_shards`, as OpenSearch does. Without a remote part it stays the cluster count.
- **`_msearch` items** that name a remote cluster run as that search, each with its own `_clusters`; the others run as
  before.
- Refusals, the remote's own role checks, `skip_unavailable` and `connect_transport_exception` are those of
  ADR 0086.

## Consequences

- Dashboards and Grafana panels that count or batch their searches work over `edge-*:logs-*`.
- `ccs_minimize_roundtrips=true` is still not how Edgewit reduces: every shard's partial is reduced on the
  coordinating node.
