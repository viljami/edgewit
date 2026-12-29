---
version: 32.0.0
---

[Copies that spare the cluster](../../guides/clustering/#copies-that-spare-the-cluster): writes go on while a large shard is copied to another node, a node sends
and takes two of them at a time, and sends at most 40 MB a second. `cluster.routing.allocation.node_concurrent_recoveries`, its `incoming` and `outgoing` forms, and
`indices.recovery.max_bytes_per_sec`, refused until now, change that
