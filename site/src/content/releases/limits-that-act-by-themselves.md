---
version: 33.0.0
---

[While every disk of a cluster is past the high watermark](../../guides/clustering/#disk-space), no new index is made. A statement of [SQL or PPL](../../guides/sql/#limits-and-defaults) ends after five minutes, and
`snapshot.max_concurrent_operations` limits how many snapshots run at once
