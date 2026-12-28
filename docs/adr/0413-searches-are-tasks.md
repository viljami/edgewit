# 0413: Searches are tasks

- Date: 2026-12-28
- Changes: [ADR 0041](0041-tasks-api.md), [ADR 0412](0412-the-top-searches.md)

## Context

`GET /_tasks` listed `_reindex`, `_update_by_query` and `_delete_by_query` only. ADR 0412 said that
`GET /_tasks?actions=*search*&detailed` shows the searches that run now; it did not. Somebody who saw a node at full load could not
find the search that caused it, nor stop it without closing its client. OpenSearch lists each search as a task, stops it with
`_cancel`, and shows the running ones with their cost at `GET /_insights/live_queries`.

## Decision

- **Every search is a task while it runs:** `indices:data/read/search` on the node that was asked, and one
  `indices:data/read/search[phase/query]` below it for the part of each node. Its description is OpenSearch's:
  `indices[shop], search_type[QUERY_THEN_FETCH], source[{…}]`. It is made only when somebody asks for the list, so a search that
  nobody looks at pays for two entries in a map.
- **`POST /_tasks/{id}/_cancel` stops it on all nodes.** The search ends with OpenSearch's `task_cancelled_exception`, "cancelled
  task with reason: by user request". A part can be stopped alone; then its shards have failed. The signal is the one that a closed
  connection and `cancel_after_time_interval` already use (ADR 0358).
- **`resource_stats` says what it used so far,** processor time and memory, from the meter of ADR 0410.
- **`GET /_insights/live_queries` puts a search and its parts together,** those first that take longest or used most.
  `use_finished_cache=true` adds those that ended: each node keeps its last 50 for 5 minutes after somebody asked, and none if
  nobody did (`search.insights.live_queries.cache.idle_timeout`; 0 turns it off).
- **`GET` and `PUT /_insights/settings`** read and change the cluster settings of ADR 0412 under short names.
- **`PUT /_cluster/settings` takes a pattern to remove settings,** `{"persistent": {"search.insights.*": null}}`, as OpenSearch does.
  It was a 400.
- **`GET /_insights/health_stats`** says how many searches each node keeps.
- **The permissions are OpenSearch's:** `cluster:admin/opensearch/insights/{live_queries,health_stats,settings/get,settings/update}`, and
  `cluster:monitor/tasks/lists` and `cluster:admin/tasks/cancel` for the tasks.

The answers, texts and errors were compared with OpenSearch 3.10.1. How a running search looks and stops is tested on Edgewit
alone, as no search is slow on both.

## Differences that stay

- A node searches all its shards in one part, so there is one part for each node, not for each shard.
- Each search of a `_msearch` is a task; there is none for the request as a whole. SQL and PPL show the searches that they make.
  Later pages of a scroll are no tasks, and the source of its start shows the `track_total_hits` that it counts with.
- Nodes keep 50 finished searches; OpenSearch keeps 1,000 and shows 50.
- `PUT /_insights/settings` refuses `grouping` and `exporter`, which Edgewit does not have; `GET` shows both as `none`.
- A wrong body or parameter is a 400 that says why, where OpenSearch 3.10.1 has a 500 from a cast or a null.
- In `health_stats` the pool of threads is empty and the queue is 0: a search is noted when it ends, by its own thread.

## Left out

`filter_by_mode`, `excluded_indices`, and the settings `recommendations.*`, `exporter.*` and `grouping.*` of query insights.

## Consequences

- What people search for is visible to whoever may list tasks with `detailed`. In the ready-made roles that is `all_access` and
  those with `cluster_monitor`, as in OpenSearch.
- While nodes of two releases are in a cluster, searches on the older ones are missing from the list.
