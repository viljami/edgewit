---
version: vNEXT
---

A write to a shard without an active primary, as during a failover, waits for one up to its `timeout` (one minute by default) as in OpenSearch, instead of failing at once with a 503. `_bulk` keeps to its `timeout` too
