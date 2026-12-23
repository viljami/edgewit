# 0140. Cluster stats from node reports

Status: accepted. Spec §4 (node and cluster APIs). Extends ADR 0022 (cluster mode) and ADR 0053 (cluster APIs).

## Context

`_cluster/stats` and `_cat/allocation` sum up every node: its machine, its process and the shard copies it holds.
`_cat/allocation` answered for one node only, also in a cluster.

## Decision

- **A node reports on itself when asked,** over the transport at `/_cluster_internal/report`: version, operating system,
  processors, its `os`, `process` and `fs` of `_nodes/stats`, and the documents, deleted documents, bytes and segments
  of each copy. Nothing is collected in the background.
- **The coordinating node joins the reports with the cluster state,** which says which copies count and which are
  primaries. Mappings and analysis come from its own catalog.
- **A node that gives no report counts as `failed`:** one that is gone, or one of an older release during a rolling
  upgrade. Its figures are left out.
- **What Edgewit does not have is left out:** `jvm`, `network_types`, `fielddata`, `query_cache` and `completion`. They
  are valid metrics, so a client that names them gets no error.

## Consequences

- One request to any node costs one small request to each other node.
- During a rolling upgrade the sums cover the upgraded nodes that were asked by an upgraded one.
