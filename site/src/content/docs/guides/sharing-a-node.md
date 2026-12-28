---
title: Sharing a node
description: Put searches in groups, so that a heavy report cannot slow down the search that somebody waits for, with OpenSearch's workload management.
---

A monthly report reads a year of data. While it runs, the page that shows whether the door is locked waits. Workload
management gives each kind of search its share of the node: a part of the processors and the memory, and a number of searches
at once (25.8.0). The API is that of OpenSearch's workload management, which there needs a plugin that its default distribution
does not have.

## Make a group

Groups are only counted until you turn their limits on:

```bash
curl -X PUT localhost:9200/_cluster/settings -H 'content-type: application/json' -d '{
  "persistent": {"wlm.workload_group.mode": "enabled"}
}'
```

Then make a group for the reports. Together they get 30 % of the processors and 20 % of the memory:

```bash
curl -X PUT localhost:9200/_wlm/workload_group -H 'content-type: application/json' -d '{
  "name": "reports",
  "resiliency_mode": "enforced",
  "resource_limits": {"cpu": 0.3, "memory": 0.2}
}'
```

```json
{"_id": "AaK4oha2GV2LwulCLGk7", "name": "reports", "resiliency_mode": "enforced", "resource_limits": {"cpu": 0.3, "memory": 0.2}, "settings": {}, "updated_at": 1798393960118}
```

The shares of all groups add up to 1 at most, for each of the two.

| `resiliency_mode` | What the limits do |
|---|---|
| `enforced` | They always hold |
| `soft` | They hold only while the node has too much to do, so the group may use what nobody else needs |
| `monitor` | They stop nothing: see what the group uses before you limit it |

## Put a search in the group

Send the `_id` of the group in the header `workloadGroupId`:

```bash
curl localhost:9200/logs/_search -H 'workloadGroupId: AaK4oha2GV2LwulCLGk7'
```

It works with `_search`, `_msearch`, `_count`, scrolls, SQL and PPL. A client library can send the header with every request, so
the report program needs one line of configuration. Searches without the header, or with an id that no group has, are not
limited.

## Let rules choose the group

A program that cannot send the header needs a rule (25.8.0). This one puts every search of an index that starts with `reports-` in
the group:

```bash
curl -X PUT localhost:9200/_rules/workload_group -H 'content-type: application/json' -d '{
  "description": "The monthly reports",
  "index_pattern": ["reports-*"],
  "workload_group": "AaK4oha2GV2LwulCLGk7"
}'
```

With security on, a rule can look at who searches, too:

```bash
curl -X PUT localhost:9200/_rules/workload_group -H 'content-type: application/json' -d '{
  "description": "What the accountants search",
  "principal": {"role": ["accounting"], "username": ["report-*"]},
  "workload_group": "AaK4oha2GV2LwulCLGk7"
}'
```

- **A rule looks at the request as it is written.** A search of `reports-2026` fits `reports-*`, a search of `*` or of an alias does
  not. A search that names no index fits no rule about indices.
- **The best fit wins** when rules name several groups: a user name before a role, the user before the indices, and a longer
  pattern before a shorter one. When two groups fit equally well, the search is in none.
- **A rule with both `principal` and `index_pattern`** needs both to fit.
- **The header still wins** over every rule.

`GET /_rules/workload_group` lists the rules, and `?index_pattern=reports-*` those with that value. `PUT` and `DELETE
/_rules/workload_group/{id}` change and remove one. A group can go only after its rules.

## What happens at the limit

- **Past 80 % of its limit,** the group gets no new search: a 429 `rejected_execution_exception` that says which resource it is.
  Send it again a little later.
- **Past 90 %,** the most expensive searches of the group are stopped, until it is under its limit again. They fail with
  `task_cancelled_exception`.

Edgewit looks at the groups once a second while searches run. A search that is over sooner is never stopped.

## Limit how many run at once

Often a number is easier to choose than a share. Each user may run two reports at once on each node:

```bash
curl -X PUT localhost:9200/_wlm/workload_group/reports -H 'content-type: application/json' -d '{
  "throttling": {"by": "username", "node_limit": 2}
}'
```

| Key | What it does |
|---|---|
| `by` | Who shares the number: each `username`, each `role`, or without it the whole group |
| `node_limit` | How many searches run at once on each node |
| `shared_limit` | How many more run at once in the whole cluster, after a node has as many as `node_limit` |

One more is a 429. `"throttling": null` takes the limits away.

## Give the searches defaults

`settings` hold for the searches of the group that say nothing of their own:

```bash
curl -X PUT localhost:9200/_wlm/workload_group/reports -H 'content-type: application/json' -d '{
  "settings": {"search.default_search_timeout": "20s", "search.max_buckets": 1000}
}'
```

| Setting | What it does |
|---|---|
| `search.default_search_timeout` | After this time a search answers with what it found |
| `search.cancel_after_time_interval` | After this time a search fails |
| `search.max_buckets` | The most buckets in one answer |
| `override_request_values` | With `true`, the two times also hold for a search that asks for others |

## Stop searches when the node is busy

You need no groups to protect a node from a search that never ends. Search backpressure (28.3.0) watches all searches without a
group. Turn it on:

```bash
curl -X PUT localhost:9200/_cluster/settings -H 'content-type: application/json' -d '{
  "persistent": {"search_backpressure.mode": "enforced"}
}'
```

Edgewit looks at the node once a second while searches run. When it was busy three times in a row, with 90 % of its processors or
70 % of the memory for searches in use, it stops the searches past one of these:

| A search that | Whole | On one node |
|---|---|---|
| runs for | 45 s | 30 s |
| used the processors for, while these are short | 30 s | 15 s |
| asked for this much of the memory, and twice what the last 100 searches did, while it is short | 2 % | 0.5 % |

On a node alone, the limits of the last column are reached first. As long as all of them together asked for less than 5 % of the memory, none is stopped. The client gets a 500:

```json
{ "error": { "root_cause": [ {
  "type": "task_cancelled_exception",
  "reason": "cancelled task with reason: cpu usage exceeded [15.6s >= 15s]"
} ] }, "status": 500 }
```

The default, `monitor_only`, stops nothing and writes a line to the log instead, so you can see first whom it would hit:

```text
[monitor_only mode] a part of a search uses too much: cpu usage exceeded [15.6s >= 15s]
```

`GET /_nodes/stats/search_backpressure` counts the searches that were done and stopped, by the reason, and shows what the running ones use.

With 4 GB of memory, 5 % are 200 MB. To catch searches that need little memory and a lot of processor time, set that limit to `0`:

```bash
curl -X PUT localhost:9200/_cluster/settings -H 'content-type: application/json' -d '{
  "persistent": {"search_backpressure.search_shard_task.total_heap_percent_threshold": 0}
}'
```

## Refuse new work when the node is busy

Search backpressure stops what runs. Admission control (28.4.0) refuses what comes new, searches and writes, before the node does any of it.
Turn it on, here from 80 % of the processors for searches:

```bash
curl -X PUT localhost:9200/_cluster/settings -H 'content-type: application/json' -d '{
  "persistent": {
    "admission_control.transport.mode": "enforced",
    "admission_control.search.cpu_usage.limit": 80
  }
}'
```

Edgewit averages the use of its processors over 30 seconds and that of the disk with its data over 2 minutes. While one is at its limit, a new search gets a
429, and so does each document of a `_bulk` that would go to a shard on this node:

```json
{ "type": "rejected_execution_exception",
  "reason": "CPU usage admission controller rejected the request for action [indices:data/write/bulk[s][p]] as CPU limit reached for action-type [INDEXING]" }
```

Send it again a little later; OpenSearch's clients do that by themselves for a 429. The next page of a scroll, reads of a document by its id and the
cluster's own APIs always go through.

Set the mode to `monitor_only` first to see how much it would refuse:

```bash
curl 'localhost:9200/_nodes/stats/admission_control,resource_usage_stats'
```

```json
{ "resource_usage_stats": { "kZ1…": {
    "timestamp": 1798469787775,
    "cpu_utilization_percent": "29.1",
    "memory_utilization_percent": "12.4",
    "io_usage_stats": { "max_io_utilization_percent": "0.5" } } },
  "admission_control": {
    "global_cpu_usage": { "transport": { "rejection_count": { "search": 40, "indexing": 10 } } },
    "global_io_usage": { "transport": { "rejection_count": {} } } } }
```

## See what each group uses

```bash
curl 'localhost:9200/_list/wlm_stats?v'
```

```text
NODE_ID                 | WORKLOAD_GROUP_ID      | TOTAL_COMPLETIONS | TOTAL_REJECTIONS | TOTAL_CANCELLATIONS | TOTAL_THROTTLED | TOTAL_WOULD_THROTTLE | CPU_USAGE | MEMORY_USAGE
AaK4oetUqepm2Hnkbe61    | AaK4oha2GV2LwulCLGk7   | 2                 | 0                | 0                   | 0               | 0                    | 0.0       | 0.0
AaK4oetUqepm2Hnkbe61    | DEFAULT_WORKLOAD_GROUP | 0                 | 0                | 0                   | 0               | 0                    | 0.0       | 0.0
No more pages available | -                      | -                 | -                | -                   | -               | -                    | -         | -
```

`GET /_wlm/stats` has the same as JSON, `/_wlm/stats/{id}` for one group and `/_wlm/{node}/stats` for one node. The counts start
again with the node. A search counts once as a whole and once for the part of each node, so one search on one node adds two.

## Settings

`PUT /_cluster/settings` changes these on a running cluster:

| Setting | Default | What it does |
|---|---|---|
| `wlm.workload_group.mode` | `monitor_only` | `enabled` limits groups, `monitor_only` counts, `disabled` does not measure either |
| `wlm.workload_group.enforcement_interval` | `1000` | Milliseconds between two looks at the groups |
| `wlm.workload_group.duress_streak` | `3` | After how many looks in a row at a busy node `soft` groups are limited |
| `wlm.workload_group.node.cpu_rejection_threshold`, `memory_…` | `0.8` | The part of its limit past which a group gets no new search |
| `wlm.workload_group.node.cpu_cancellation_threshold`, `memory_…` | `0.9` | The part of its limit past which searches are stopped |
| `node.workload_group.max_count` | `100` | How many groups there may be |
| `wlm.autotagging.max_rules` | `200` | How many rules there may be, from 10 to 500 |

For [searches without a group](#stop-searches-when-the-node-is-busy) (28.3.0), where `*` is `search_task` for whole searches
and `search_shard_task` for the part of one node:

| Setting `search_backpressure.…` | Default | What it does |
|---|---|---|
| `mode` | `monitor_only` | `enforced` stops searches, `monitor_only` names them in the log, `disabled` does not look |
| `node_duress.cpu_threshold`, `node_duress.heap_threshold` | `0.9`, `0.7` | From which share of its processors, and of the memory, a node is busy |
| `node_duress.num_successive_breaches` | `3` | After how many looks in a row |
| `*.elapsed_time_millis_threshold` | `45000`, `30000` | How long a search may run on a busy node |
| `*.cpu_time_millis_threshold` | `30000`, `15000` | How long it may use the processors |
| `*.heap_percent_threshold` | `0.02`, `0.005` | Which share of the memory it may ask for |
| `*.heap_variance`, `*.heap_moving_average_window_size` | `2.0`, `100` | How many times the average of the last searches that must be as well, and of how many |
| `*.total_heap_percent_threshold` | `0.05` | The share of the memory that all of them must have asked for before one is stopped |
| `*.cancellation_rate`, `*.cancellation_ratio` | `0.003`, `0.1` | How many may be stopped for each millisecond, and for each search that is done |
| `*.cancellation_burst` | `5.0`, `10.0` | How many may be stopped at once |

| Setting `admission_control.…` | Default | What it does |
|---|---|---|
| `transport.mode` | `disabled` | `enforced` refuses new work, `monitor_only` counts it, `disabled` does not look |
| `transport.cpu_usage.mode_override`, `transport.io_usage.mode_override` | the mode | The mode for the processors, or for the disk |
| `search.cpu_usage.limit`, `indexing.cpu_usage.limit` | `95` | From how many percent of the processors searches, or writes, are refused |
| `search.io_usage.limit`, `indexing.io_usage.limit` | `95` | The same for the time that the disk is busy |

The averages cover `node.resource.tracker.global_cpu_usage.window_duration` (`30s`), `….global_io_usage.window_duration` (`120s`) and, for the memory,
`….global_jvmmp.window_duration` (`30s`).

## Who may change groups

With security on, `cluster:admin/opensearch/wlm/workload_group/*` allows a role to make, change, show and delete groups, and
`cluster:monitor/wlm/stats` to read the counts. For rules it is `cluster:admin/opensearch/rule/*`. Anyone who may search can name any group, as in OpenSearch: groups keep
programs out of each other's way, they do not lock anyone out.

In a cluster, upgrade every node before you make groups. An older node does not know them.
