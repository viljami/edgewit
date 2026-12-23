# 0211. Weights share the searches between zones

Status: accepted. Spec §4 and §6. Builds on ADRs 0024, 0058 and 0210.

## Context

An operator who upgrades or repairs one zone wants its nodes to get no searches first, and a share of them again
afterwards. OpenSearch has weighted routing for this: `PUT /_cluster/routing/awareness/{attribute}/weights` gives each
value of an awareness attribute a weight, and a zone of weight 0 gets no searches.

## Decision

- **The weights are a metadata file,** `weighted_routing.json`, that the cluster manager writes and publishes as it does the
  cluster settings. `_version` starts at -1 and rises with each change; a change that names another version is a 409, so
  two operators do not undo each other's work.
- **The coordinating node applies them.** It lays the copies of a shard side by side, each as wide as its node's weight, and
  reads the one a point falls on. For a search without a `preference` the points are multiples of the golden ratio, which
  fill the range evenly from the first search on. For a custom string the point is its hash, so the same string reads the
  same copy while the weights stay.
- **Weights come before adaptive selection,** as in OpenSearch: a node that is fast does not get more than its share.
- **A shard with no copy but in a zone of weight 0 is read there** (`cluster.routing.weighted.fail_open`), and
  `_nodes/stats/weighted_routing` counts it. With `false` the shard fails.
- **Preferences:** `_primary`, `_replica`, `_local` and `_only_local` are not weighted. `_only_nodes` and `_prefer_nodes` are a
  403 while weights are set, unless `cluster.routing.weighted.strict` is `false`.
- **Every node must run 10.1** before weights can be set, since an older node would search the zone all the same.

## Consequences

- Only searches are weighted. Writes, `GET /{index}/_doc/{id}` and `_mget` go to the primary, wherever it is. OpenSearch
  weighs the two reads as well.
- Health and allocation are as before: a zone of weight 0 keeps its copies and follows every write.
- An empty body is a 400, where OpenSearch fails with a 500. A weight that is no finite number is refused, where OpenSearch
  takes `NaN` and then cannot search.
