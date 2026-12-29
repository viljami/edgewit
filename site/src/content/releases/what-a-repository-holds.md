---
version: 32.0.0
---

`GET /_remotestore/metadata/{index}` shows [what the repository holds of each shard](../../guides/clustering/#keep-shards-in-object-storage) of an index kept in object storage: its commits, their files and the log, also when the shard's
node is lost
