# 0464: Monitors look at ten APIs, of other clusters too

- Date: 2026-12-29
- Changes: [ADR 0195](0195-alerting.md), [ADR 0085](0085-remote-clusters.md)

## Context

A `cluster_metrics_monitor` could ask `_cluster/health`, `_cluster/stats`, `_cluster/settings` and `_nodes/stats`, without `path_params`, and only about its
own cluster. OpenSearch 3.10.1 has six more APIs, takes `path_params` and `clusters`, and lists the indices of other clusters for whoever writes a monitor. A trigger
in Edgewit could not go through a list either, so it could not ask whether any of the rows of `_cat/indices` is red.

## Decision

- **Ten APIs:** besides the four, `_cat/indices`, `_cat/shards`, `_cat/recovery`, `_cat/snapshots`, `_cat/tasks` and `_cat/pending_tasks`. As in OpenSearch, the rows
  of the first two are below `indices` and `shards`, and the others have the form of their JSON API, such as `_recovery`.
- **`clusters`** names [remote clusters](0085-remote-clusters.md). The result has the answer of each below its name. When one of them is not the own cluster,
  the condition is asked about each cluster alone, and the alert has the names of those that it holds for as `clusters`.
- **Another cluster is asked over the transport** (`/_cluster_internal/remote_metrics`). It answers only the requests that monitors make, all `GET`, and with the
  permissions that its own roles give the user who wrote the monitor.
- **`GET /_plugins/_alerting/remote/indexes`** lists indices with their health, and on request with their mappings.
- **`plugins.alerting.cross_cluster_monitoring_enabled`** (`true`) turns both off. Monitors that name clusters then look at their own, as in OpenSearch.
- **Conditions have loops:** `for (x in list) { … }` and `for (def x : list) { … }` over a list, `keySet()` or `values()`, and `map[x]` with the name from a loop.
  No script changes anything, so a loop is a search for the first entry that its body returns something for. A body that always returns is refused, as in Painless.
  All loops of one run look at 100,000 entries at most.

## Breaking

An input is checked as OpenSearch does it. These were taken and are a 400 now:

- `api_type` without `path` or `url`,
- a `url` with another host than `localhost` or another port than `9200`; Edgewit had read only its path,
- a `path` and a `url` that differ.

Monitors that are stored already keep working: Edgewit has written `path` and `url` in full since 10.0.0.

## Divergences

- **A `url` is kept without its query.** OpenSearch keeps it, and then cannot read the monitor again: each `GET` of it is a 400.
- **Patterns** such as `logs-*` work for `_cat/indices` and `_cat/shards` too. OpenSearch fails the run.
- The rows have the columns that Edgewit's `_cat` APIs have, fewer than OpenSearch's.
- Counted loops (`for (int i = 0; …)`) and `while` stay refused when the monitor is written.

## Consequences

One monitor in one cluster can watch all the others. If one of them does not answer, the run fails and opens an alert in the state `ERROR`, which names it.
