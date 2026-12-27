# 0412: The searches that cost most

- Date: 2026-12-27
- Changes: [ADR 0410](0410-groups-of-searches-with-limits.md)

## Context

A group with limits helps once it is known which searches are expensive. The slow log names those past a time that somebody
chose before, for each index. OpenSearch's query insights keep the top searches by time, processor and memory without any
setup: `GET /_insights/top_queries`. Edgewit measured what each search costs (ADR 0410) and threw it away at its end.

## Decision

- **Each node keeps the top searches that it was asked for, in memory:** for each metric (`latency`, `cpu`, `memory`) the 10
  highest of this window of 5 minutes, and those of the window before. Windows start at whole multiples of their length.
- **`GET /_insights/top_queries` asks all nodes** and sorts what they have; `/{node_id}` asks those it names.
- **A record is made only for a search that is among the top ones.** The others cost a comparison of three numbers under one lock.
- **The nodes that do a part of a search say what it cost in a header of their answer,** `x-edgewit-cost`. The answers
  themselves do not change, so nodes of older releases work along: their parts are missing from the cost.
- **These count:** `_search`, the start of a scroll, `_count`, each search of a `_msearch`, SQL and PPL. These do not: the later
  pages of a scroll, a search with `profile` (measuring makes it slower) and one whose index does not exist.
- **The settings are OpenSearch's:** `search.insights.top_queries.{latency,cpu,memory}.{enabled,top_n_size,window_size}` and
  `search.insights.top_queries.max_source_length`.
- **The permission is OpenSearch's too,** `cluster:admin/opensearch/insights/top_queries`. The answer shows what others searched
  for, so no ready-made role but `all_access` has it.

The parameters, the errors and the records were compared with OpenSearch 3.10.1.

## Differences that stay

- OpenSearch also writes the records into an index for each day (`top_queries-…`) and answers `from` and `to` from there.
  Edgewit has the last two windows, and none after a restart. An index that grows by itself is a poor default for a small disk;
  `search.insights.top_queries.exporter.*` are unknown settings.
- A search shows at once; OpenSearch takes up to 5 seconds.
- `task_resource_usages` has one entry for the part of each node, not for each shard and the whole. `total_shards` is 0 for a
  search that failed.
- `phase_latency_map` has the whole time in `query`: Edgewit finds and reads the hits of a shard in one step.
- `recommendations=true` adds an empty list to each record. OpenSearch 3.10 does the same, as it has no rule that would
  recommend anything.

## Left out

- **Similar searches as one** (`grouping.*`). It needs OpenSearch's description of the structure of a query, letter by letter, to
  give the same groups. Workload rules and `X-Opaque-Id` say already where a search comes from.
- **Searches that run now** (`_insights/live_queries`): `GET /_tasks?actions=*search*&detailed` shows them.
- **`_insights/settings` and `_insights/health_stats`**: the first repeats `_cluster/settings`, the second counts the queues of
  a Java plugin.
- `excluded_indices`, `filter_by_mode` and `recommendations.*`.

## Consequences

- A record holds up to 512 KiB of the search it is about. With the default settings a node has 60 at most; who raises
  `top_n_size` on a small machine should lower `max_source_length`.
- Searches of users become visible to whoever may read the records.
