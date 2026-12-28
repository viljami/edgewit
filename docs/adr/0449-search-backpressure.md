# 0449: Search backpressure

- Date: 2026-12-28
- Changes: [ADR 0410](0410-groups-of-searches-with-limits.md), [ADR 0413](0413-searches-are-tasks.md)

## Context

A search that groups by a field with millions of values can keep every processor of a small machine busy for minutes. The queue of searches (ADR 0125) then
refuses new ones, workload groups (ADR 0410) help those who made groups, and `_cancel` (ADR 0413) needs somebody who looks. OpenSearch has search backpressure for
the rest: while a node is short of processors or memory, it stops the searches that use the most. Edgewit refused its settings.

## Decision

- **OpenSearch's rules, settings and numbers.** 25 settings `search_backpressure.*` with its defaults, checks and texts, and
  `GET /_nodes/stats/search_backpressure`. The default mode is `monitor_only`, so an update stops nobody's search.
- **A node is short** of processors when this process keeps 90 % of them busy, and of memory when the running searches keep 70 % of what the request breaker counts
  against, at three looks in a row. A look is every second, and only while a search runs: an idle node does nothing.
- **What goes:** a search that ran for 45 s, used the processors for 30 s, or asked for 2 % of the memory and twice as much as the last 100 searches did; for the part of
  a search 30 s, 15 s and 0.5 %. The time always counts, the other two while the node is short of just that. Nothing goes while all searches together asked for less than 5 % of the
  memory.
- **How many:** two buckets of tokens, one filled by time (3 a second), one by searches that are done (1 for 10). A look ends when both are empty.
- **The searches of a workload group are left to it** while groups are limited, as in OpenSearch.
- **The rules are in `edgewit-workload::pressure`**, without IO: the buckets, the average and the reasons. `crates/edgewit::workload::pressure` looks and stops.

## Differences that stay

- **A whole search used what its parts on that node did.** OpenSearch counts for it only what the node that was asked does itself, putting the results
  together. There a whole search rarely goes for its processor time; here one goes that is made of many small parts.
- A part is what one node does of a search, not one shard (ADR 0413), so `completion_count` of `search_shard_task` is lower.
- The longest search goes first. OpenSearch has no order.
- A client always learns the reason. OpenSearch says `The query has been cancelled` when the thread of the search notices first.
- `monitor_only` names a search in the log once, not at every look.
- `cancellation_limit_reached_count` counts for whole searches and for parts apart; in OpenSearch, a look that ends for one ends for both.
- `search_backpressure.interval_millis`, which only the configuration file of OpenSearch takes, is always 1000.
- The five settings about native memory are refused: they watch memory outside of the Java heap, and Edgewit has one kind of memory.
