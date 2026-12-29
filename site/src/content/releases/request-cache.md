---
version: 32.0.0
---

[The same question again](../../guides/aggregations/#the-same-question-again): each shard keeps what it found for a count or an aggregation, and answers the
same request from memory until it has other documents to show. `request_cache`, `indices.requests.cache.*` and `_cache/clear` work as in OpenSearch, and
`_stats` counts hits and misses
