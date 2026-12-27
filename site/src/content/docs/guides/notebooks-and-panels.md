---
title: Notebooks and panels
description: Save the notebooks, panels, queries and charts of OpenSearch Dashboards' Observability in Edgewit, and choose who sees them.
---

OpenSearch Dashboards saves what people make on its Observability pages through an API of its own. Edgewit has that API
(25.4.0): a notebook, a panel, a query or a chart is one document of the index `.opensearch-observability`, which
[snapshots](../backups/) hold like any other.

## Save, change, delete

```sh
curl -X POST localhost:9200/_plugins/_observability/object -H 'Content-Type: application/json' -d '{
  "objectId": "slow-requests",
  "savedQuery": {
    "name": "Slow requests",
    "query": "source=logs | where took > 1000",
    "selected_date_range": {"start": "now-1d", "end": "now", "text": ""}
  }
}'

curl -X PUT localhost:9200/_plugins/_observability/object/slow-requests -H 'Content-Type: application/json' -d '{
  "savedQuery": {"name": "Requests over a second"}
}'

curl -X DELETE localhost:9200/_plugins/_observability/object/slow-requests
```

Without an `objectId` the answer has a new one. The change keeps the query and the dates, because its body does not have
them.

| Type | What it holds |
|---|---|
| `notebook` | `paragraphs` with their input and output |
| `savedQuery` | `query`, dates, a timestamp and fields |
| `savedVisualization` | A query and the `type` of its chart |
| `operationalPanel` | `visualizations` with their places, `timeRange` and `queryFilter` |
| `application` | `baseQuery`, `servicesEntities`, `traceGroups` |
| `timestamp` | The time field of an index |

## Find them

```sh
curl 'localhost:9200/_plugins/_observability/object?objectType=savedQuery&name=requests&sortField=name'
```

| Parameter | Meaning |
|---|---|
| `objectType` | One or more types, with commas between them |
| `name`, `query` | All these words in the name, or a [query string](../how-a-query-is-read/) for it |
| `createdTimeMs`, `lastUpdatedTimeMs` | A time in milliseconds, or two with `..` between them |
| `objectIdList` | These ids; a 404 names those that are missing |
| `sortField`, `sortOrder` | `lastUpdatedTimeMs` (the default), `createdTimeMs` or `name`; `asc` or `desc` |
| `fromIndex`, `maxItems` | The page: the first 100 by default |

## Who sees them

With [security](../users-and-roles/) on, an object belongs to the [tenant](../users-and-roles/#dashboards-tenants) of the request that made it, and
only requests in that tenant see it. The user needs a role with access to the tenant, and with write access to change anything in it. A role that reads the index `.opensearch-observability` itself sees the objects of all tenants. Two cluster settings narrow it further:

| Setting | Values |
|---|---|
| `opensearch.observability.access.filterBy` | `NoFilter` (the default): everybody in the tenant. `User`: who made it. `Roles`, `BackendRoles`: who shares one with its maker |
| `opensearch.observability.access.adminAccess` | `AllObservabilityObjects` (the default): users with `all_access` see all objects of the tenant. `Standard`: they are treated like the others |
