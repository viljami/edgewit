---
version: 11.0.0
---

`preference=_only_nodes:` takes names, patterns and attributes such as `zone:a` besides node ids, and answers a 400 when none of the nodes holds a shard, as OpenSearch does
