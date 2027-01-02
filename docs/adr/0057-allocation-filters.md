# 0057. Allocation filters: require, include and exclude nodes by attribute

Status: accepted. Spec §4 (index settings) and §5 (cluster mode). Builds on ADR 0022 (allocation), ADR 0024
(moves) and ADR 0055 (moves off nodes a copy may not stay on). Part 1 of milestone C8 ("filters, awareness,
explain, reroute") of the clustering plan.

## Context

Operators steer shards with OpenSearch's allocation filters: `cluster.routing.allocation.exclude._name` empties a
node before it is decommissioned, `index.routing.allocation.require.<attr>` pins hot indices to hot nodes. Edgewit
accepted none of the index filters and kept the cluster ones without applying them.

## Decision

- **Settings.** `cluster.routing.allocation.{require,include,exclude}.<attribute>` are cluster settings and
  `index.routing.allocation.{require,include,exclude}.<attribute>` dynamic index settings, in OpenSearch's forms
  (prefixed, nested, plain), shown back nested under `routing.allocation`. An empty value sets no filter; `null`
  removes one.
- **Matching is OpenSearch's `DiscoveryNodeFilters`:** `require` needs every attribute to match (and, as
  OpenSearch does, every value of a name or attribute), `include` needs one value of one attribute, and `exclude`
  refuses a node that matches one. Attributes are `_name`, `_id`, `_host`, `_ip`, `_host_ip`, `_publish_ip` and the
  `node.attr.*` names; values are comma-separated with `*` wildcards. Edgewit knows one address per node, its
  published transport host, so the three address attributes all match it.
- **Allocation applies both levels,** cluster then index, as OpenSearch's filter decider: a new primary or replica,
  and a count-balancing move, goes only to a node that passes. A copy on a node that no longer passes moves off with
  ADR 0055's move, one at a time and replicas first, to the least-loaded node that passes and is below the low
  watermark. The filters travel in the metadata (`Metadata.filters`, `IndexShards.filters`), so every node decides
  the same.
- **Version gate.** Older nodes would allocate without filters, so allocation applies them only once every member
  runs 3.18.0 or later.

## Consequences

- `PUT _cluster/settings {"persistent": {"cluster.routing.allocation.exclude._name": "n3"}}` drains `n3`; setting
  it back to `null` lets the balancer fill it again.
- A primary whose only allowed nodes are gone waits unassigned (`red`), as in OpenSearch.
- **Divergences:** no `_tier` filters (tiers came later, ADR 0517, and go by roles); host names are not resolved, so `_host` matches
  the published host as written; `index.routing.allocation.total_shards_per_node` and `initial_recovery` are not
  supported. The filters apply only in a cluster.
