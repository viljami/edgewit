---
title: Upgrading to 39.0
description: In Edgewit 39.0, a sidecar plugin cannot be named _directquery, and a PPL source whose name starts with that of a data source is a metric.
---

Edgewit 39.0 reads [the metrics of a Prometheus server in PPL](../../guides/prometheus-in-ppl/). One name is taken for that. Nothing changes on disk, and in a cluster the nodes can be upgraded one by one.

| | Until 38.x | From 39.0 |
|---|---|---|
| A [sidecar plugin](../../guides/plugins/) named `_directquery` | Gets the requests to `/_plugins/_directquery` | Edgewit does not start: the API is its own |

## What to do

If `plugins.sidecars` or `EDGEWIT_PLUGINS__SIDECARS` lists `_directquery`, remove it to use Edgewit's own API, or give it another name, such as `_my_directquery=http://sidecar:9300`. Its paths and its permissions, `cluster:admin/edgewit/plugins/_my_directquery/read` and `…/write`, change with the name.

Once you make a data source, `source=prom.up` in PPL is the metric `up` of the source `prom`, also when there is an index `prom.up`. Give a source a name that no index starts with.
