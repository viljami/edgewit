---
version: 32.0.0
---

[Snapshot repositories do what their settings say](../../guides/backups/#share-a-repository-between-clusters): one with `readonly: true` is only read, `max_snapshot_bytes_per_sec` (40 MB) and `max_restore_bytes_per_sec` limit
the speed on each node, and `chunk_size` the size of the files. Wrong values are refused. Writes no longer wait until a snapshot of their shard is stored
