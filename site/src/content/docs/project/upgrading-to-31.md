---
title: Upgrading to 31.0
description: In Edgewit 31.0, a cluster metrics monitor needs a path or a URL on localhost:9200, and _stats refuses metrics it does not know, as in OpenSearch.
---

Edgewit 31.0 [watches other clusters](../../guides/alerting/#watch-the-cluster-and-others), and checks what a `cluster_metrics_monitor` looks at as OpenSearch does.
Monitors that are saved already keep working. Nothing changes on disk, and in a cluster the nodes can be upgraded one by one.

## Inputs of cluster metrics monitors

These could be saved and are a 400 now:

| `uri` input | Before | Since 31.0 |
|---|---|---|
| `{"api_type": "CLUSTER_HEALTH"}` | looks at `_cluster/health` | `The uri.api_type field, uri.path field, or uri.uri field must be defined.` |
| `{"url": "http://edge-1:9200/_cluster/health"}` | looks at `_cluster/health` of its own cluster | `Only host 'localhost' is supported.` |
| `{"url": "http://localhost:9201/_cluster/health"}` | the same | `Only port '9200' is supported.` |
| a `path` and a `url` that differ | looks at the `path` | `The provided URL and URI fields form different URLs.` |

Give a `path`: `{"uri": {"path": "_cluster/health"}}`. It works on any port. To look at `edge-1`, make it a
[remote cluster](../../guides/remote-clusters/) and name it: `{"uri": {"path": "_cluster/health", "clusters": ["edge-1"]}}`.

A `path` of no such API is still a 400, with another text: `The API could not be determined from the provided URI.`

## Metrics of `_stats`

A list of metrics is checked too. `GET /_stats/suggest` is a 400, `request [/_stats/suggest] contains unrecognized metric: [suggest]`: suggestions are
counted under `search`. So is `GET /_stats/_all,docs`. Ask for `_all`, or for single metrics.

`_stats` and `_nodes/stats` have more fields now, and counters that were always 0, such as `get.total`, [count](../../guides/cat/#what-each-shard-did).
`_cat/nodes` shows the heap, the memory, the processor and the load as numbers, where it had `-`.
