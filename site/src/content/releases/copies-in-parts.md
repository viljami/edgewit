---
version: 33.1.0
---

Snapshots, restores and copies of a shard to another node [no longer hold the whole shard in memory](../../guides/backups/#take-and-restore-a-snapshot): a snapshot of 400 MB
took 395 MB on top, and now takes 24 MB. Writes no longer wait while the shard is read
