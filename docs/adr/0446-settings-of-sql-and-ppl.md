# 0446: 12 settings of SQL and PPL

- Date: 2026-12-28
- Changes: [ADR 0402](0402-explanations-counts-and-settings-of-sql.md), [ADR 0409](0409-ppl-commands-that-read-several-searches.md)

## Context

OpenSearch's SQL plugin has 40 settings. Edgewit knew the two that switch a language off. The others that change an answer were constants in Edgewit: 10,000 rows, a
cursor of one minute, ten matches of `rex`, and PPL without right, full and cross joins.

## Decision

- **12 settings work as in OpenSearch**, with its checks and texts; the list is in the [spec](../spec.md).
- **`plugins.query.size_limit` cuts every answer**, as in OpenSearch: groups, `DISTINCT` and rows that PPL computed too. Edgewit had let these pass 10,000, so this is part of
  a major version. Totals and subqueries still read everything.
- **It may be larger than what a search answers.** Such a statement reads its rows page by page, as a subquery does. The same way answers `LIMIT 10 OFFSET 20000`, which was a 400.
- **The three costly joins** are the left join with the sides that it keeps changed. The rows of the search that meet none come last.
- **`plugins.ppl.join.subsearch_maxout` is 0 by default, which is no limit.** OpenSearch's default is 50,000: a join of a larger index then leaves rows out without a word. Edgewit
  reads all, or answers with a 429 where the memory does not suffice ([ADR 0409](0409-ppl-commands-that-read-several-searches.md)).
- **A method or a mode of `patterns` that does not exist is refused when it is set.** OpenSearch takes any text, and then every `patterns` fails.

## Differences that stay

- A `JOIN` of SQL ends at `size_limit` or at 10,000 rows, whichever is more. OpenSearch's older engine, which runs it, has neither.
- `_explain` shows the size of the default limit.
- Not taken: `plugins.query.buckets`, `plugins.query.memory_limit`, `plugins.ppl.query.timeout` and `plugins.sql.slowlog`, which tune parts that Edgewit does not have;
  `plugins.query.max_expression_depth`; `plugins.ppl.subsearch.maxout`, as PPL had no conditions with a search in brackets yet (there since [ADR 0447](0447-ppl-searches-in-brackets.md)); `plugins.calcite.enabled`, as there is one engine.
