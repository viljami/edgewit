# 0410: Groups of searches, each with its limits

- Date: 2026-12-27
- Changes: [ADR 0125](0125-search-queue.md), [ADR 0358](0358-the-last-parameters-of-a-search.md)

## Context

A dashboard with a heavy aggregation takes the processors away from the search that opens a door. The queue of searches
(ADR 0125) limits how many run at once, whoever sent them. OpenSearch's workload management puts searches in groups, each
with a share of the node and a number of searches at once. Edgewit had none of its 13 requests.

## Decision

- **`edgewit-workload` knows the rules and has no IO:** what a group is, which bodies are refused and with which words, and
  who may have one more place. The server keeps the groups, measures the searches and stops them.
- **The header `workloadGroupId` puts a search in a group**, by its id, as in OpenSearch. A search without it, or with an id
  that nobody has, counts under `DEFAULT_WORKLOAD_GROUP`, which has no limits. A node sends the header on with the parts of a
  search, so every node knows the group.
- **Groups are kept in `<data_dir>/workload.json`** on every node and change through the log of the cluster, like templates.
  They change only while `wlm.workload_group.mode` is `enabled`; the default is `monitor_only`, which counts and limits nothing.
- **A search is measured where it runs.** The thread that runs it reads its own processor time and the memory that the
  circuit breaker gave it, wherever it already checks if it should stop. Nothing is measured per document.
- **While searches run, one task looks at them** every `wlm.workload_group.enforcement_interval`. It adds up each group and stops
  the most expensive searches of one that is over its limit times the cancellation threshold. A new search of a group that
  was over its rejection threshold at the last look is a 429. No search runs, no task.
- **`soft` groups are limited only while the node has too much to do:** `duress_streak` looks in a row that found the machine's
  processors at 90 % or more, or 70 % of the node's memory kept by searches.
- **`throttling` limits how many searches run at once**, of the group, or of each user or role in it. `node_limit` is counted by
  each node on its own. Past it, a search takes one of the places of `shared_limit`, which one node counts for the whole
  cluster: the live node with the highest hash of the group and user. A place that is not renewed within 60 seconds is free
  again, so a node that dies holds none.
- **A group can set** `search.default_search_timeout`, `search.cancel_after_time_interval` and `search.max_buckets` for its searches;
  `override_request_values` puts them before what a search says itself.

The expected answers were recorded from OpenSearch 3.10.1 with the plugin `workload-management` added. OpenSearch's default
distribution lacks that plugin, so CI compares only `_wlm/stats` and `_list/wlm_stats` with it, which are in the core.

## Differences that stay

- A share of memory is of the memory that the node may use, not of a Java heap.
- `total_completions` counts one for a search and one for each node's part of it, where OpenSearch counts a task for each
  shard. The searches of a `_msearch` on a single node run one after another, so together they take one place and count as one.
- SQL and PPL count too, and so do `_count` and the pages of a scroll.
- A body without `name`, `resiliency_mode` or `resource_limits`, or with limits that are no object, is a 400 (500 in
  OpenSearch). Errors of the parser have no line and column.
- `search.max_concurrent_shard_requests` and `search.batched_reduce_size` are checked and do nothing.
- The id of a group has 20 characters instead of 22. `format=json` of `_list/wlm_stats` has the key `|` once in a row, where
  OpenSearch repeats it.
- When the node that counts a shared limit does not answer, the search is refused, and says so.

## Consequences

- An older node in a cluster does not know the groups: its searches count for none until it is upgraded.
- A search that is stopped fails with `task_cancelled_exception`, which names the group and the limit.
- A group limits searches only. Writes have their own limit (ADR 0120).
