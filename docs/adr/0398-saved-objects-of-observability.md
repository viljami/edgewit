# 0398: The objects that Dashboards' Observability saves

- Date: 2026-12-27
- Changes: [ADR 0091](0091-dashboards-tenants.md)

## Context

OpenSearch Dashboards saves the notebooks, panels, queries, charts, applications and timestamps of its Observability pages
through `_plugins/_observability/object`. All seven requests of the plugin were missing.

## Decision

- **An object is a document of `.opensearch-observability`**, the plugin's index with the plugin's mapping, so a snapshot
  taken from OpenSearch brings its objects along. The index is made with the first object, not with the first request.
- **A body is read as the plugin reads it.** An object keeps the parts that its type has, plain values become texts, and
  what is unknown is dropped. Errors have the plugin's words and statuses.
- **A write is seen by the next list.** The plugin's lists follow at the next refresh.
- **Who sees an object** follows the plugin: the tenant of the request (`securitytenant`), and in it
  `opensearch.observability.access.{filterBy,adminAccess,ignoreRoles}`. `…general.defaultItemsQueryCount` is there too.
- **A tenant needs a permission.** Edgewit answers a 403 unless a role gives the user the tenant that the header names, for
  writes with write access, as it does for the saved objects of Dashboards.

## Differences that stay

- A list that cannot be searched, such as `createdTimeMs=x` or `maxItems=20000`, is a 400 with the reason; the plugin
  answers 500, `all shards failed`.
- An unknown object inside a date range, a token or another inner part is dropped. The plugin reads its fields as those of
  the part around it and loses what follows.
- The index is hidden, and the plugin's `opensearch.observability.polling.*` and `…general.operationTimeoutMs` are unknown
  settings: Edgewit has nothing that they would change.
- `_local/stats` counts answers and errors as the plugin does, by whole minutes. The counts of errors that Edgewit cannot
  have stay 0.

## Consequences

- The pages of Dashboards that use these requests are not tested against Edgewit.
- In a cluster every node answers: it reads and writes the index as a client would.
