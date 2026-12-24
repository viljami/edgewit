---
version: 11.0.0
---

With `index.replication.type: SEGMENT`, a replica whose primary dies while it copies deletions keeps its last commit: its shard could no longer refresh until now, since 8.2.0
