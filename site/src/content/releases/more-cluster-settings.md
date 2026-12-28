---
version: 28.0.0
---

27 more [cluster settings](../../guides/configuration/#cluster-settings): the replicas and the refresh interval of new indices, how many shards, characters and
open scrolls a search may ask for, how many processors a pipeline has, and how large a `_cat` table gets. `cluster.blocks.create_index` and
`cluster.indices.close.enable` refuse to create and to close indices. A [slow log](../../guides/configuration/#find-slow-searches-and-writes) with one line for
each request. **Breaking:** a `query_string` of more than 32,000 characters is a 400 ([upgrading](../../project/upgrading-to-28/))
