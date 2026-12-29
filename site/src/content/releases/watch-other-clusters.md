---
version: 31.0.0
---

Monitors of the state of a cluster look at ten APIs instead of four, `_cat/indices` and `_cat/shards` among them, and at [other clusters](../../guides/alerting/#watch-the-cluster-and-others). Conditions have loops: `for (row in ctx.results[0].indices) { … }`. An input without `path` or `url`, or with another host than `localhost:9200`, is a 400
