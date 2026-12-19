# 0046. SQL queries

Status: accepted. Spec §5. Follows ADR 0008 and ADR 0040.

## Context

OpenSearch's SQL plugin answers `SELECT` statements at `_plugins/_sql`. Dashboards' Query Workbench, JDBC and ODBC
drivers and scripts use it, and it is the most asked-for plugin API Edgewit lacked. The plugin turns a statement into
a search, pushing the condition, order and limits down to the query DSL, and answers in its own formats. Edgewit
already has that search, so SQL is a translation and a rendering, not a second engine. The whole of SQL and PPL takes
four milestones; this is the first.
<https://docs.opensearch.org/3.10/search-plugins/sql/index/>

## Decision

Milestone 1 of SQL and PPL (3.7.0) delivers `GET|POST /_plugins/_sql` with `{"query": "<statement>"}`:

- **Statements:** `SELECT` of fields (dotted, `` `quoted` ``, with `AS` aliases) or `*`, `FROM` one index expression
  (names, patterns, aliases), `WHERE` with `=`, `!=`/`<>`, `<`, `<=`, `>`, `>=`, `[NOT] IN`, `[NOT] BETWEEN`,
  `[NOT] LIKE` (`%`, `_`, without case), `IS [NOT] NULL`, `AND`, `OR`, `NOT` and parentheses, `ORDER BY` fields with
  `ASC`/`DESC` and `NULLS FIRST`/`LAST`, `LIMIT` and `OFFSET` (and MySQL's `LIMIT offset, count`).
- **As the plugin pushes them down:** `=` is a `term` (on a `text` field's `keyword` multi-field when it has one),
  `!=` also needs the field, `LIKE` is a case-insensitive `wildcard`, rows without the sort field come first
  ascending and last descending.
- **The answer:** `jdbc` by default (`schema` with names, aliases and SQL types such as `timestamp` for dates and
  `object` for objects, `datarows`, `total`, `size`, `status`), `csv` (with the formula sanitizing that `sanitize`
  turns off) and `raw`. `*` lists the top-level fields in the order of the plugin's Java `HashMap`, which Edgewit
  reproduces. Dates show as `yyyy-MM-dd HH:mm:ss[.SSS]` in UTC.
- **Errors** as the plugin's, with `reason`, `details` and `type`: `ParserException` with the token and position,
  `EOFParserException`, `SQLFeatureNotSupportedException` for a statement that is no query,
  `SemanticCheckException` for an unknown field, `IllegalArgumentException` for a bad payload or format, and the
  engine's errors (such as `IndexNotFoundException`, 404) wrapped as the plugin wraps them.
- **Security:** `cluster:admin/opensearch/ql/sql/query`, and `indices:data/read/search` on the statement's index.
  Document- and field-level security apply: a hidden field is unknown to the statement.

## Consequences

- **Not supported yet (400, "not supported by Edgewit yet"):** in a cluster, paging with `fetch_size` (cursors),
  formats other than `jdbc`, `csv` and `raw`, and an order by a `text` field without a `keyword` multi-field. A
  statement with `GROUP BY`, functions, expressions, joins or subqueries gets a parser error.
- **Documented divergences:** a statement answers at most 10 000 rows (the search result window); parser errors name
  Edgewit's token and position, which can differ from the plugin's for statements its grammar reads differently.
- Milestone 2: `GROUP BY` with aggregates, `HAVING`, `SHOW TABLES` and `DESCRIBE`. Milestone 3: PPL. Milestone 4:
  functions and cursors.
