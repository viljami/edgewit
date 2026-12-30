---
title: Upgrading to 36.0
description: In Edgewit 36.0, a sidecar plugin cannot have the name of an API that Edgewit serves itself, such as _alerting. Edgewit does not start until it is renamed.
---

Edgewit 36.0 refuses to start when a [sidecar plugin](../../guides/plugins/) has the name of an API that Edgewit serves itself. Nothing changes on disk, and in a cluster the nodes can be upgraded one by one.

You are affected only if `plugins.sidecars` (or `EDGEWIT_PLUGINS__SIDECARS`) lists one of these names:

`_alerting`, `_anomaly_detection`, `_flow_framework`, `_knn`, `_ltr`, `_neural`, `_notifications`, `_observability`, `_query`, `_refresh_search_analyzers`, `_replication`, `_search_relevance`, `_security_analytics`

`_security`, `_sql`, `_ppl`, `_ism`, `_rollup`, `_transform`, `_sm`, `_ml` and `_asynchronous_search` were refused before.

## Why

Such a sidecar got every request to `/_plugins/<name>`, so it hid Edgewit's own API without a word. Its requests were also checked with the permissions of the sidecar, `cluster:admin/edgewit/plugins/_alerting/…`, and not with those of the alerting API.

## What to do

Edgewit stops at the start with an error such as this one:

```
invalid config: plugins.sidecars (from EDGEWIT_PLUGINS__SIDECARS): sidecar [_alerting]: _plugins/_alerting is served by Edgewit itself
```

Before you upgrade, do one of these:

- **Use Edgewit's own API**: remove the sidecar from the list. Its data does not move to Edgewit, so create your monitors, channels or models again. Give your roles the permissions of the API, such as `cluster:admin/opendistro/alerting/*`.
- **Keep the sidecar under another name**: `_my_alerting=http://alerting:9300`, for example. Its paths are then under `/_plugins/_my_alerting`, for your clients and for the sidecar itself, which gets the path as the client sent it. Change the roles to `cluster:admin/edgewit/plugins/_my_alerting/read` and `…/write`.
