---
title: Upgrading to 27.0
description: In Edgewit 27.0, a URL parameter with a value that OpenSearch refuses is a 400, and _cluster/health waits for the nodes and copies you name.
---

Edgewit 27.0 reads URL parameters as strictly as OpenSearch does. A client that works with OpenSearch has nothing to change. Nothing changes on disk, and in
a cluster the nodes can be upgraded one by one.

## Health that waits

`_cluster/health` took `wait_for_nodes`, `wait_for_active_shards` and `wait_for_no_initializing_shards` and answered at once. Now it waits, and answers with
a 408 and `"timed_out": true` when `timeout` (30 seconds by default) comes first:

```sh
curl 'localhost:9200/_cluster/health?wait_for_nodes=ge(3)&timeout=1m'
```

`ge(3)` is OpenSearch's other way to write `>=3`. Edgewit takes `<` and `>` in a URL only as `%3C` and `%3E`.

A script or a probe that asks a single node for `wait_for_active_shards=all` waits for as long as an index asks for replicas. Ask for
`wait_for_status=yellow` there, or set `number_of_replicas` to 0.

## What is a 400 now

| In the URL | Where | Instead |
|---|---|---|
| a time such as `timeout=x` or `timeout=10` | every endpoint that has the parameter | a number with a unit: `10s` |
| a flag such as `flush=yes` | `_forcemerge`, `_flush`, `_cache/clear`, `_stats`, `_cluster/state`, templates, aliases, snapshots | `true` or `false` |
| `wait_for_active_shards=ALL`, `index-setting` or a word | writes, `_open`, `_close`, by-query requests, `_reindex` | `all` or a number; without it the setting of the index counts |
| `slices=0`, `scroll=x` | `_delete_by_query`, `_update_by_query`, `_reindex` | `auto` or a number from 1; a time |
| `df`, `analyzer`, `default_operator`, `analyze_wildcard`, `lenient` without `q` | `_search`, `_count`, `_explain` | leave them out: they shape only `q` |
| `q` beside a body | `_count` | one of the two |
| `timeout` | `GET /_cluster/settings`, `GET /_snapshot`, component and index templates | leave it out |
| `master_timeout`, `cluster_manager_timeout` | data streams, `_cat/recovery`, `_ingest/pipeline/_simulate`, points in time | leave it out |
| `master_timeout` | `_search/pipeline` | `cluster_manager_timeout` |
| `help` with an index or other name | `_cat` tables | `_cat/indices?help` |

The answer names the parameter:

```json
{"error": {"type": "illegal_argument_exception", "reason": "failed to parse setting [timeout] with value [10] as a time value: unit is missing or unrecognized"}, "status": 400}
```

## What to do

- **Look for `400` in the log of your clients** after the upgrade of one node. No request in the table changes data before it is refused.
- **Look at scripts that wait for the cluster:** they now do.
