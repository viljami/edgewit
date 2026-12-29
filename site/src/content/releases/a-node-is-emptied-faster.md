---
version: 34.0.0
---

A node that is full, excluded or drained is [emptied](../../guides/clustering/#copies-that-spare-the-cluster) by several copies at once, two to each other node, instead of one in the whole cluster. `indices.replication.max_bytes_per_sec` limits what segment replication sends
