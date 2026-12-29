---
version: 31.0.0
---

[What each shard did](../../guides/cat/#what-each-shard-did): `_stats` has all sixteen metrics of OpenSearch, and `_cat/indices`,
`_cat/shards` and `_cat/nodes` all of its columns, 379 in all: writes, reads, searches, merges, open scrolls, load and disk.
A metric that does not exist is refused, and so is `_all` beside others
