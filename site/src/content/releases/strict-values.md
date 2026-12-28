---
version: 27.0.0
---

**Breaking:** a value that OpenSearch refuses in the URL is a 400, such as `timeout=x`, `slices=0` or `df` without `q`, also where it changes nothing.
`_cluster/health` waits for `wait_for_nodes`, `wait_for_active_shards` and `wait_for_no_initializing_shards`, which it had passed over.
[Upgrading to 27.0](../../project/upgrading-to-27/)
