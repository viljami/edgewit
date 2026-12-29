# 0480: The indices of a request in a parameter

- Date: 2026-12-29
- Changes: [ADR 0237](0237-fields-searched-by-default.md), [ADR 0211](0211-weighted-routing.md)

## Context

OpenSearch puts the parts of a path among the parameters, so `/_search?index=logs` is `/logs/_search` there. Edgewit refused
`index` as unknown on every path. Two more parameters were refused that OpenSearch takes: `master_timeout` for dangling indices,
and `ensure_node_weighed_in` of the cluster health, with which a load balancer finds the nodes that take no searches.

## Decision

- **`index` moves into the path before anything reads it**, so routing between nodes, permissions and the handlers see one request.
  This holds for the paths that have indices in OpenSearch: searches, counts, `_bulk`, statistics, settings, `_cat` and others.
  The indices of the path itself win. `index=` alone means every index. A mapping is changed by path only.
  The cluster state calls them `indices`, as in OpenSearch.
- **`GET /_cluster/health?local=true&ensure_node_weighed_in=true`** answers a 421 `node_weighed_away_exception` on a data node whose
  awareness attribute has the weight 0, and a 424 `node_decommissioned_exception` on one that was taken out.

## Not chosen

- A parameter in each handler: some 45 places, each of which could forget the permissions.

## Consequences

- With security on, `/_search?index=logs` needs the permissions of `/logs/_search`.
