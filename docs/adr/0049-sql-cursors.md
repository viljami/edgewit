# 0049. SQL cursors

Status: accepted. Spec §5. Follows ADR 0034, ADR 0046 and ADR 0048.

## Context

A SQL statement answers at most 10 000 rows at once (ADR 0046). OpenSearch's SQL plugin pages larger answers with
`fetch_size`: the first page comes with a `cursor`, each `{"cursor": ...}` request answers the next page, and
`_plugins/_sql/close` frees it. JDBC and ODBC drivers page this way. Edgewit already has scrolls (ADR 0034), which read
pages from searchers pinned when they open. This is the first half of milestone 4 of SQL and PPL; functions follow.
<https://docs.opensearch.org/3.10/search-plugins/sql/sql-ppl-api/#paginating-results>

## Decision

3.10.0 adds:

- **`fetch_size`** on a `SELECT` without `GROUP BY` or `OFFSET`, in `jdbc`: the first page of `fetch_size` rows and a
  `cursor` while a page is full and the statement's `LIMIT` is not reached. The pages come from a scroll owned by the
  caller, kept alive a minute after each page (the plugin's `plugins.sql.cursor.keep_alive`), and freed after the
  last page.
- **`{"cursor": "..."}`** answers the next page. As the plugin does, a statement without `LIMIT` answers each page
  with its `schema`, and `total` and `size` of the page; one with `LIMIT` answers `total` as the rows of the whole
  statement on the first page, and only `datarows` on the later ones.
- **`POST /_plugins/_sql/close`** with `{"cursor": "..."}` frees the scroll and answers `{"succeeded": true}`.
- **Cursors** are `n:` and hexadecimal like the plugin's, and name the scroll, the statement, the page size and the
  rows still to send. Text that does not read as one is the plugin's 500 "Unsupported cursor"; a cursor whose scroll
  expired or was freed is its 404 `SearchPhaseExecutionException`. A negative `fetch_size` is a 400.
- **Security:** a page needs `cluster:admin/opensearch/ql/sql/query`, and only the user who opened the cursor may read
  or close it; the scroll reads only what that user could read when it opened.
- **PPL** reads `fetch_size` as the most rows to answer, without a cursor, as the plugin does.

## Consequences

- **Documented divergences:** `fetch_size` with `GROUP BY` or `OFFSET` answers all rows at once (the plugin's legacy
  engine pages them in its own shapes); `csv` and `raw` answer the first page only, as the plugin does.
- Milestone 4's second half: functions (SQL's and PPL's `eval`), and PPL's `dedup`, `top` and `rare`.
