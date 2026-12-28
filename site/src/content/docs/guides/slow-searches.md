---
title: Slow searches
description: Ask a search what each of its parts took, and find the clause to change.
---

Since 9.0.0, `"profile": true` in a search tells what each clause, aggregation and fetch took on every shard. The answer
has OpenSearch's form, so tools that draw it work with Edgewit too.

If you do not know yet which search is slow, [ask for the slowest](#find-the-searches-that-cost-most), or let the
[slow log](../configuration/#find-slow-searches-and-writes) write down each one past a limit.

```bash
curl 'localhost:9200/shop/_search?filter_path=profile' -H 'content-type: application/json' -d '{
  "profile": true,
  "query": {"bool": {
    "must": {"match": {"title": "red mug"}},
    "filter": [{"wildcard": {"shop": "*-1*"}}, {"range": {"price": {"lt": 20}}}]
  }},
  "aggs": {"shops": {"terms": {"field": "shop"}}}
}'
```

A search that is slow because it reads a lot can [run while you do something else](../long-searches/), and a group for it keeps it from
[slowing down the others](../sharing-a-node/) (25.8.0). A busy node can
[stop the longest ones itself](../sharing-a-node/#stop-searches-when-the-node-is-busy) (28.3.0).

## Find the searches that cost most

Edgewit remembers the searches that took longest, without any setup (25.8.0):

```bash
curl 'localhost:9200/_insights/top_queries'
```

```json
{ "top_queries": [ {
  "timestamp": 1798398467479, "id": "ab8d9a2e-1f5a-4c4c-9d3e-6b0f7c1f2a3b",
  "source": "{\"query\":{\"wildcard\":{\"title\":\"*mug*\"}}}", "indices": ["shop"],
  "node_id": "AaKyukdMrrs31wWjnJlN", "total_shards": 1, "failed": false, "labels": { "X-Opaque-Id": "search-box" },
  "measurements": {
    "latency": { "number": 412, "count": 1, "aggregationType": "NONE" },
    "cpu": { "number": 398120411, "count": 1, "aggregationType": "NONE" },
    "memory": { "number": 73400320, "count": 1, "aggregationType": "NONE" }
  }
} ] }
```

`latency` is in milliseconds, `cpu` in nanoseconds of all processors together, `memory` in bytes. The answer above is shortened; a
record also has the workload group, the cost on each node, and with security on the user and their roles.

- **`?type=cpu` and `?type=memory`** list those that used most of the processors or of the memory. A search that waits is slow and
  cheap; one that is fast and expensive slows down the others.
- **The list has the last 5 to 10 minutes:** the 10 highest of this window of 5 minutes and of the one before. Windows start at
  whole multiples of their length. A restart forgets them.
- **`?from=2026-12-27T10:00:00Z&to=2026-12-27T10:05:00Z`** leaves only searches that started then, and `?id=` a single one.
  `?verbose=false` leaves out the sources.
- **All nodes answer.** `/_insights/top_queries/{node}` shows the searches that this node was asked for.
- **Give your programs a name** with the header `X-Opaque-Id`. It comes back in `labels`, so you know who sent the search.

What counts: `_search`, `_count`, each search of a `_msearch`, SQL and PPL. The later pages of a scroll and searches with `profile`
do not.

| Setting | Default | What it does |
|---|---|---|
| `search.insights.top_queries.latency.enabled`, `cpu.…`, `memory.…` | `true` | Whether this list is kept |
| `search.insights.top_queries.latency.top_n_size`, `cpu.…`, `memory.…` | `10` | How many searches of a window, from 1 to 100 |
| `search.insights.top_queries.latency.window_size`, `cpu.…`, `memory.…` | `5m` | How long a window is: `1m`, `5m`, `10m`, `30m`, or whole hours up to `1d` |
| `search.insights.top_queries.max_source_length` | `524288` | How many characters of a search are kept; `0` keeps none |

### Count similar searches together

An application sends one search a thousand times with other words. Each takes 40 ms, so none is ever in the list. Group them (30.0.0):

```bash
curl -X PUT localhost:9200/_cluster/settings -H 'content-type: application/json' -d '{
  "persistent": { "search.insights.top_queries.grouping.group_by": "similarity" }
}'
```

```json
{ "query_group_hashcode": "83e92df8653802b2e24216d93aca7895", "group_by": "SIMILARITY",
  "source": "{\"query\":{\"term\":{\"k\":\"a\"}}}",
  "measurements": { "latency": { "number": 41200, "count": 1030, "aggregationType": "AVERAGE" } } }
```

`number` is the sum: 41,200 ms for 1,030 searches, 40 ms each. The highest average comes first. Similar searches have the same queries, aggregations and sort orders on the same fields,
whatever the values. `source` is the first of them. The group has the same name in OpenSearch.

| Setting | Default | What it does |
|---|---|---|
| `search.insights.top_queries.grouping.group_by` | `none` | `similarity` groups them; a change starts the lists anew |
| `search.insights.top_queries.grouping.attributes.field_name`, `….field_type` | `true` | Whether searches on other fields, or on fields of other types, are other groups |
| `search.insights.top_queries.grouping.max_groups_excluding_topn` | `100` | How many groups are counted in a window beside the top ones, up to 10,000; searches of further groups are left out |

### Look at last night

Without a setting, a node remembers two windows. To keep the top searches of each window for days (30.0.0):

```bash
curl -X PUT localhost:9200/_cluster/settings -H 'content-type: application/json' -d '{
  "persistent": { "search.insights.top_queries.exporter.type": "local_index" }
}'
```

Each day gets an index such as `top_queries-2026.12.28-19111`, which you can search like any other. `?from=…&to=…` reads it for you:

```bash
curl 'localhost:9200/_insights/top_queries?type=cpu&from=2026-12-28T01:00:00.000Z&to=2026-12-28T05:00:00.000Z'
```

It finds up to 500. The indices are deleted after 7 days; `search.insights.top_queries.exporter.delete_after_days` takes 0 to 180, and 0 deletes them all.
With `exporter.type: debug` the searches go to the log instead. OpenSearch writes the indices unless you turn it off; Edgewit writes them when you turn it on.

### Leave some out

- **Indices:** `"search.insights.top_queries.excluded_indices": ["health-*", "logs"]` ignores each search that reads one of them (30.0.0).
- **Other people's searches:** `search.insights.top_queries.filter_by_mode` is `none`, `username` or `backend_roles` (30.0.0). With `username` users see their own searches, with
  `backend_roles` those of their team as well, in this list and among the [running ones](#stop-a-search). Users with the role `all_access` see all. Without security everybody sees an empty
  list. Whoever may read the indices `top_queries-*` still sees all that is in them.

### Settings

Change them with `PUT /_cluster/settings`, or under shorter names with `PUT /_insights/settings` (25.13.0):
`{"cpu": {"enabled": true, "top_n_size": 5, "window_size": "1h"}}`. The list shows what others searched for: with security on, reading it needs
`cluster:admin/opensearch/insights/top_queries`.

## Stop a search

A search that runs is a task (25.13.0). This lists all of them, the one that has run longest first:

```bash
curl 'localhost:9200/_insights/live_queries'
```

```json
{ "live_queries": [ {
  "id": "AaKyukdMrrs31wWjnJlN:812", "status": "running", "start_time": 1798398467479,
  "total_latency_millis": 9120, "total_cpu_nanos": 34120411000, "total_memory_bytes": 73400320,
  "coordinator_task": {
    "task_id": "AaKyukdMrrs31wWjnJlN:812", "node_id": "AaKyukdMrrs31wWjnJlN", "action": "indices:data/read/search",
    "description": "indices[shop], search_type[QUERY_THEN_FETCH], source[{\"query\":{\"wildcard\":{\"title\":\"*mug*\"}}}]"
  },
  "shard_tasks": [ { "task_id": "AaKyukdMrrs31wWjnJlN:813", "action": "indices:data/read/search[phase/query]" } ]
} ] }
```

The answer is shortened. Stop the search by its `id`, on whichever node it runs:

```bash
curl -X POST 'localhost:9200/_tasks/AaKyukdMrrs31wWjnJlN:812/_cancel'
```

Its client gets an error with the reason `cancelled task with reason: by user request`.

- **`?sort=cpu` and `?sort=memory`** put those first that used most, `?size=5` shows five.
- **`?use_finished_cache=true`** adds `finished_queries`. From the first such request on, each node keeps the last 50 searches that
  ended, until nobody has asked for 5 minutes (`search.insights.live_queries.cache.idle_timeout`).
- **`GET /_tasks?actions=*search*&detailed`** lists the same searches among the other tasks, and `POST /_tasks/_cancel?actions=*search*`
  stops all of them.

With security on, looking needs `cluster:admin/opensearch/insights/live_queries` and stopping `cluster:admin/tasks/cancel`.

## The query

`profile.shards[].searches[].query` is a tree of the clauses. Without the `breakdown`, this one reads:

| Clause | `time_in_nanos` |
|---|---|
| `BooleanQuery` `+(title:red title:mug) #shop:*-1* #IndexOrDocValuesQuery(…)` | 54,906,922 |
| &nbsp;&nbsp;`WildcardQuery` `shop:*-1*` | 16,613,325 |
| &nbsp;&nbsp;`IndexOrDocValuesQuery` `price:[* TO 20}` | 7,273,678 |
| &nbsp;&nbsp;`BooleanQuery` `title:red title:mug` | 23,508,106 |

A clause's time includes that of the clauses under it: the wildcard is 16.6 of the 54.9 ms. `breakdown` splits it:

| Work | What Edgewit does |
|---|---|
| `create_weight` | reads the query, finds the terms of a pattern, reads the objects of a `nested` query |
| `build_scorer` | opens the lists of documents in a segment |
| `next_doc` | goes to the next match; most of it in the clause that leads |
| `advance` | goes to a document that another clause found |
| `score` | scores a match |

Each has a `_count`: how many times it was done. A filter with an `advance_count` near the size of the index is asked
about almost every document.

## The rest

- `searches[].collector`: the whole query phase of the shard, with the aggregations as a child. This is the search as it
  runs without `profile`.
- `searches[].rewrite_time`: building the query.
- `aggregations`: each one with `collect_count`, the documents it read. Its time includes the aggregations inside it.
- `fetch`: reading and showing the hits of the page, highlights included.

## Buckets in buckets

A `terms` with many values shows a few of them, and Edgewit collects what is inside for those alone. A million documents,
with 1,000 keywords and 1,000 numbers:

| Inside the 10 most common keywords | Time | When every bucket is filled |
|---|---|---|
| `avg` of the number | 10 ms | 60 ms |
| `cardinality` of the number | 12 ms | 324 ms |
| `terms` of the number, `terms` of the keyword in it | 17 ms | 1,322 ms |

Edgewit fills every bucket when it has to:

- the index, or the pattern that you search, has more than one shard
- `order` names an aggregation inside
- `missing`, `include`, `exclude` or `min_doc_count: 0`
- a field with several values in a document, or a number with fractions
- an `auto_date_histogram` or a `sampler` inside

If you need one of these, ask in two searches: first the `terms` alone, then what is inside with a query on the values
that you chose.

## Which page searches the most

Name what a search is for in `stats`, or in the URL as `?stats=search-box`:

```sh
curl 'localhost:9200/shop/_search' -H 'Content-Type: application/json' -d '{
  "query": { "match": { "name": "lamp" } },
  "stats": ["search-box"]
}'

curl 'localhost:9200/shop/_stats/search?groups=*&filter_path=_all.total.search.groups.*.query*'
```

```json
{ "_all": { "total": { "search": { "groups": {
  "search-box": { "query_total": 1, "query_time_in_millis": 0, "query_current": 0 }
} } } } }
```

`groups` takes names, `*` patterns or `_all`; `_nodes/stats/indices/search` takes it too. The counts start at 0 when the server starts, one per
shard searched. Keep the names few: a shard counts 1,000 of them.

## Busy threads

When everything is slow at once, look at the node instead of the search (25.4.0):

```sh
curl 'localhost:9200/_nodes/hot_threads?threads=2'
```

```
::: {edgewit}{AaKyukdMrrs31wWjnJlN}{AaKyukdMrrs31wWjnJlN}{127.0.0.1}{127.0.0.1:9200}{dimr}
   Hot threads at 2026-12-27T13:05:30.638Z, interval=500ms, busiestThreads=2, ignoreIdleThreads=true:

   26.2% (131.2ms out of 500ms) cpu usage by thread 'tokio-rt-worker[26172]'

   24.1% (120.2ms out of 500ms) cpu usage by thread 'tokio-rt-worker[26170]'
```

A thread near 100% keeps a processor to itself. When none is, the searches wait: for the disk (`_nodes/stats/fs,os`) or for
their turn (`_nodes/stats/thread_pool`). `_nodes/usage` counts which APIs and aggregations a node ran since it started.

## What to know

- Hits, scores and aggregations are the same with and without `profile`. Edgewit runs the search as always, then twice
  more to time it, so a profiled search costs about three.
- Clauses that Edgewit runs together, such as nested `bool`s, are timed apart. Their sum can be more than `collector`.
- The timed runs find the data in memory. When `took` is far above `collector`, the time went to reading the disk or
  waiting for other searches.
- A user whose roles hide documents (`dls`) gets a 403, as in OpenSearch.
