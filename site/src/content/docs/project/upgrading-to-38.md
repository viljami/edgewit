---
title: Upgrading to 38.0
description: In Edgewit 38.0, a sidecar plugin cannot be named _forecast, and an anomaly detector of a sum or a count sees 0 when no documents come.
---

Edgewit 38.0 has OpenSearch's [forecasting](../../guides/forecasting/). Two things change for that. Nothing changes on disk, and in a cluster the nodes can be upgraded one by one.

| | Until 37.x | From 38.0 |
|---|---|---|
| A [sidecar plugin](../../guides/plugins/) named `_forecast` | Gets the requests to `/_plugins/_forecast` | Edgewit does not start: the API is its own |
| An interval without documents, in a [detector](../../guides/anomaly-detection/) of a sum or a count | Missing: an error, or what `imputation_option` says | 0, as in OpenSearch |

Detectors of an average, a minimum or a maximum work as before, and so does a look at old documents.

## What to do

**Sidecars:** if `plugins.sidecars` or `EDGEWIT_PLUGINS__SIDECARS` lists `_forecast`, remove it to use Edgewit's own API, or give it another name, such as `_my_forecast=http://forecast:9300`. Its paths and its permissions, `cluster:admin/edgewit/plugins/_my_forecast/read` and `…/write`, change with the name.

**Detectors:** a detector that counts now also tells you when documents stop coming. Where they come only now and then, and that is usual, this makes no difference after some 30 intervals: the zeros become part of what is usual. To leave empty intervals out as before, add a feature with an average, which is missing in them:

```json
{"feature_name": "any", "feature_enabled": true, "aggregation_query": {"any": {"avg": {"field": "amps"}}}}
```
