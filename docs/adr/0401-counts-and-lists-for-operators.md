# 0401: Vector search counts, one index of a snapshot, and lists for operators

- Date: 2026-12-27
- Changes: [ADR 0187](0187-vector-search.md), [ADR 0065](0065-snapshot-status-clone-verify.md)

## Context

Eleven requests that monitoring tools and runbooks for OpenSearch send were unknown paths: `_plugins/_knn/stats`, the
snapshot status of some indices, `_filecache/prune`, `_dangling` and the older form of the voting exclusions.

## Decision

- **`_plugins/_knn/stats` has every name that OpenSearch's plugin has.** Edgewit counts what it does: searches of vectors by `k`,
  `max_distance` and `min_score`, those with a filter, and scripts with `knn_score`, on each shard, since the node started. The
  others stay at zero because there is nothing to count: no native graph outside the index, no trained model, no build on
  another machine.
- **`_snapshot/{repository}/{snapshot}/{index}/_status`** describes the indices named and nothing else, from the same files of
  the repository as the status of the whole snapshot. Several repositories or snapshots are OpenSearch's 400.
- **`_filecache/prune`** empties the cache of parts of searchable snapshots on the nodes with the role `warm`. A search that
  is reading a part keeps it open; the next search downloads it again.
- **`_dangling` is an empty list, and an import or a deletion is a 400.** An index that was deleted while a
  node was away goes from its disk as soon as the node reads the cluster's state, so none can dangle.
- **`_cluster/voting_config_exclusions/{node_name}`** is `node_names` in the path.

## Differences that stay

- OpenSearch counts most vector searches twice for each shard, once as it rewrites the query. Edgewit counts them once.
- `_blockcache/prune`, `_cat/pit_segments`, `_tier` (now ADR 0517), `_upgrade` and the k-NN models stay unknown.

## Consequences

- A vector search costs one more atomic addition per shard.
