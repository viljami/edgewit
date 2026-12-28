---
version: 25.11.0
---

`_bulk/stream` is [a bulk request that stays open](../../guides/ingestion/#one-request-that-stays-open): each batch is answered while the client still sends, without a plugin. `_cat/pit_segments` shows [the disk space that points in time hold](../../guides/cat/#disk-space-that-points-in-time-hold), and `_cluster/settings/_describe` [the default and the limits of a setting](../../guides/configuration/#cluster-settings). `_upgrade` and `_blockcache/prune` are there too
