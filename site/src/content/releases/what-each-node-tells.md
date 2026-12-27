---
version: 25.4.0
---

[`_list`](../../guides/cat/#thousands-of-indices) shows indices and shards in pages, `_nodes/hot_threads` the [busiest threads](../../guides/slow-searches/#busy-threads) and `_nodes/usage` how often each API was called. `_plugins/_refresh_search_analyzers` reads [changed files of synonyms](../../guides/custom-analyzers/#words-from-files) while the index stays open. `_cat/shards` lists closed indices too. A path names nodes by their role too: `_nodes/data:true/stats`
