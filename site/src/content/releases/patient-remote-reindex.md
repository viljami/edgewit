---
version: 32.0.0
---

[A copy from another cluster](../../guides/moving-from-opensearch/) outlives a restart of that cluster: `_reindex` with `source.remote` asks again for a batch
after a 429, any 5xx or a refused connection, 15 times by default. `reindex.remote.retry.max_count` and `reindex.remote.retry.initial_backoff` change that. If the
other cluster skipped documents on the way, the answer says so in `failures`
