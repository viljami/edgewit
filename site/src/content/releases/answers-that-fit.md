---
version: 11.0.0
---

`_msearch` and `_mget` count the answers they keep towards `indices.breaker.request.limit`. Before, a request of less than 1 KB with many searches could stop a node; now the items without room get a 429
