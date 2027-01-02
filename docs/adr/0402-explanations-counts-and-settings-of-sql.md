# 0402: Explanations, counts and settings of SQL and PPL

- Date: 2026-12-27
- Changed by: [ADR 0513](0513-metrics-of-prometheus.md), which has data sources
- Changes: [ADR 0046](0046-sql-queries.md), [ADR 0048](0048-ppl.md)

## Context

Of OpenSearch's SQL plugin, Edgewit answered statements and nothing else. A user could not see what a slow statement
searches, Query Workbench's **Explain** button got "no handler found", and an operator could neither count statements nor
switch a language off.

## Decision

- **`_sql/_explain` and `_ppl/_explain` show the operators that Edgewit runs**, in the shape of OpenSearch's plugin: each works
  on the rows of the one below it, and the lowest holds the search. The search is the one that Edgewit sends, so a user
  can copy it into `_search`. Nothing is searched for an explanation; the fields and types of the statement are checked, and
  the user needs the permissions of the statement itself.
- **`_sql/stats` and `_ppl/stats` have every name that OpenSearch's plugin has.** Edgewit counts the statements, those refused with a
  4xx and those that failed with a 5xx, on the node that got them. `request_total` counts since the node started; the others
  show the last whole minute. The counts of what Edgewit does not have, such as queries on Spark, stay at zero.
- **`plugins.sql.enabled` and `plugins.ppl.enabled`** switch a language off, with OpenSearch's errors.
- **`PUT _plugins/_query/settings`** takes the settings of SQL and PPL and passes over all others, as OpenSearch does. It needs the
  permission to change cluster settings.
- **`_query/_datasources` is an empty list.** Edgewit reads its own indices only. Making or changing a data source stays an unknown
  path: a request that could only refuse would count as an API that Edgewit does not have.

## Differences that stay

- OpenSearch 3.10.1 explains PPL as the plans of its second engine, Calcite. Edgewit has no Calcite and shows the operators that
  OpenSearch shows with `plugins.calcite.enabled: false`. `format=yaml` and the modes `simple`, `cost` and `extended` show those plans in
  other forms, and are a 400.
- OpenSearch sends computed conditions, orders and groups of SQL to the shards as scripts. Edgewit computes them on the node that
  got the statement, so its tree has a `FilterOperator` or an `AggregationOperator` where OpenSearch's has only the search.
- `JOIN`, subqueries, `SHOW` and `DESCRIBE` are not explained. What the first two search depends on the rows; for the last two,
  OpenSearch prints the name of a Java object.
- The other settings of the plugin, such as `plugins.query.size_limit`, stay unknown and are refused.
- `format` that SQL does not know is now OpenSearch's error, where Edgewit had one of its own.

## Consequences

- A statement costs two or three more counts, each behind a lock held for a few instructions.
