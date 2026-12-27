---
title: Searches that take a while
description: Start a search, get an id, and read the result later, with OpenSearch's asynchronous search API.
---

A search that reads a year of data may take longer than a proxy or a browser waits. Since 22.3.0 you can start it, leave,
and fetch the result later. The API is that of OpenSearch's asynchronous search plugin, so its clients work unchanged.

## Start a search

```bash
curl -X POST 'localhost:9200/logs-*/_plugins/_asynchronous_search?keep_on_completion=true&wait_for_completion_timeout=1s' \
  -H 'content-type: application/json' -d '{
  "size": 0,
  "aggs": {"by_month": {"date_histogram": {"field": "@timestamp", "calendar_interval": "month"}}}
}'
```

The body is that of any `_search`, and the URL takes the same parameters. If the search is done within
`wait_for_completion_timeout`, the answer has its result. If not, it has an `id`:

```json
{
  "id": "ZWRnZXdpdC1hc3luYzpRbW…",
  "state": "RUNNING",
  "start_time_in_millis": 1798267373841,
  "expiration_time_in_millis": 1798353773841,
  "response": {"took": 1002, "timed_out": false, "_shards": {"total": 12, "successful": 0, "skipped": 0, "failed": 0}, "hits": {"max_score": null, "hits": []}}
}
```

| Parameter | Default | What it does |
|---|---|---|
| `wait_for_completion_timeout` | `1s` | How long the request waits for the result. `0ms` answers at once |
| `keep_on_completion` | `false` | Keeps the result when the search is done |
| `keep_alive` | `1d` | How long the search and its result exist, from now. At least `1m` |

Set `keep_on_completion=true` when you mean to come back. Without it, a result that no request waits for is lost.

## Fetch the result

```bash
curl "localhost:9200/_plugins/_asynchronous_search/$ID?wait_for_completion_timeout=30s"
```

| `state` | What it means |
|---|---|
| `RUNNING` | The search goes on. Ask again, or wait with `wait_for_completion_timeout` |
| `PERSISTING` | Done, and the result is being written to disk |
| `STORE_RESIDENT` | Done, and read from disk |
| `CLOSED` | Done, and not kept: this answer is the only one |

`keep_alive` in this request sets a new end for the result. `DELETE` on the same path stops a search that runs, and deletes
a result that you no longer need.

If the search itself fails, for example because the index does not exist, the status is still 200 and the answer has an
`error` in place of the `response`. OpenSearch does the same. Check for it.

## Who can read a result

With security on, a user needs these permissions besides the right to read the indices:

```bash
curl -X PUT 'localhost:9200/_plugins/_security/api/roles/long_searches' -H 'content-type: application/json' -d '{
  "cluster_permissions": ["cluster:admin/opendistro/asynchronous_search/*"],
  "index_permissions": [{"index_patterns": ["logs-*"], "allowed_actions": ["read"]}]
}'
```

`…/submit`, `…/get`, `…/delete` and `…/stats` can be given one by one.

A result is for users who have every backend role of the user who sent the search. Others get a 404, as if it did not exist.
Hidden documents and fields were left out when the search ran, by the roles of the user who sent it.

## Limits

These are cluster settings, which `PUT /_cluster/settings` changes on a running node:

| Setting | Default | What it limits |
|---|---|---|
| `plugins.asynchronous_search.node_concurrent_running_searches` | `20` | Searches at a time on one node; one more is a 429 |
| `plugins.asynchronous_search.max_search_running_time` | `12h` | How long a search may run before it is stopped |
| `plugins.asynchronous_search.max_keep_alive` | `5d` | The longest `keep_alive` |
| `plugins.asynchronous_search.max_wait_for_completion_timeout` | `1m` | The longest wait of a request that starts a search |
| `plugins.asynchronous_search.persist_search_failures` | `false` | Whether the error of a failed search is kept too |

`GET /_plugins/_asynchronous_search/stats` counts the searches of each node.

## Where results are

A result is a file in the data directory, so it survives a restart, and with [encryption on disk](../encryption/) it is
encrypted. In a cluster it is on the node that you sent the search to. Any node can fetch it, but it is gone if that node is.

A search that runs when its node stops is lost, as in OpenSearch.
