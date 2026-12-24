---
version: 11.0.0
---

A search in a cluster reads the [copy of each shard that is likely to answer first](../../guides/clustering/#searches-on-every-copy), as in OpenSearch: `cluster.routing.use_adaptive_replica_selection`, and `adaptive_selection` in `_nodes/stats`
