# 0047. SQL aggregates and the catalog

Status: accepted. Spec §5. Follows ADR 0046.

## Context

ADR 0046 delivered `SELECT ... WHERE ... ORDER BY ... LIMIT` at `_plugins/_sql`. Reports and the Query Workbench
mostly ask for counts and sums by group, and tools list the indices and their fields before they query. OpenSearch's
SQL plugin pushes a grouped statement down as a `composite` aggregation of the group fields with metric aggregations
under it, then applies `HAVING` and the order to the groups. This is milestone 2 of four.
<https://docs.opensearch.org/3.10/search-plugins/sql/sql/aggregations/>
<https://docs.opensearch.org/3.10/search-plugins/sql/sql/metadata/>

## Decision

Milestone 2 (3.8.0) adds to `_plugins/_sql`:

- **Aggregates:** `count(*)`, `count(field)`, `count(DISTINCT field)`, `sum`, `avg`, `min` and `max`, with or without
  `GROUP BY` of one or more fields, and `HAVING` on the grouped rows (by alias or by the aggregate as written).
  `ORDER BY` reads a group field, an alias or an aggregate; `LIMIT` and `OFFSET` apply to the groups.
- **As the plugin shows them:** groups in key order with a missing value first; a field not grouped by shows `null`;
  `count` is a `long`, `avg` a `double`, and `sum`, `min` and `max` keep the field's type (whole for integer fields,
  timestamps for dates); an empty group's `sum` is 0 and its other aggregates `null`. A statement of aggregates
  without `GROUP BY` answers one row, even when nothing matches.
- **How:** a search of no hits whose aggregations are a `composite` of `terms` on the group fields (a `text` field's
  `keyword` multi-field), paged by `after_key` 1000 groups at a time, with `value_count`, `cardinality`, `sum`,
  `avg`, `min` and `max` under it. Edgewit's `composite` does not yet show a bucket for a missing value
  (`missing_bucket`), so a statement grouped by n fields runs one pass for each subset of them that may be missing,
  filtering those out with `exists`, and merges the groups. `HAVING`, the order and the limits then run on the
  groups in the server.
- **The catalog:** `SHOW TABLES LIKE <pattern>` lists the indices, and `DESCRIBE TABLES LIKE <pattern> [COLUMNS LIKE
  <pattern>]` their fields (objects and the fields in them, not multi-fields), in the plugin's JDBC metadata columns
  and order (fields in the plugin's Java `HashMap` order, numbered per index). `%` and `_` are the patterns' wild
  cards. A malformed statement gets the plugin's "Expected syntax example" error.
- **Security:** `SHOW` and `DESCRIBE` need `indices:admin/mappings/get` on the pattern's indices; a grouped `SELECT`
  needs `indices:data/read/search` like any other, and document- and field-level security apply to its groups.

## Consequences

- **Documented divergences:** grouping by a `text` field without a `keyword` multi-field is refused as unsupported
  rather than with the engine's error; a statement grouped by many fields runs 2^n passes; `SHOW` and `DESCRIBE`
  read the pattern strictly, where the plugin ignores some trailing words.
- Spin-off: Edgewit's `composite` aggregation ignores `missing_bucket` and shows a `boolean` key as 0 or 1 where
  OpenSearch shows `true` or `false`.
- Milestone 3: PPL. Milestone 4: functions and cursors.
