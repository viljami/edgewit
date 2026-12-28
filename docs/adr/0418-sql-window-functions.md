# 0418: SQL's window functions

- Date: 2026-12-28
- Changes: [ADR 0331](0331-sql-joins-and-subqueries-in-from.md)

## Context

OpenSearch 3.10.1's SQL has `ROW_NUMBER()`, `RANK()`, `DENSE_RANK()` and the aggregates with `OVER (PARTITION BY … ORDER BY …)`. Edgewit refused them. It also
refused other columns after `*`, which statements with a window often have.

## Decision

- **A statement with a window reads its rows first**, as one with a join does (ADR 0331): the conditions go to the index, only the fields that are named are
  kept, and rows and values count towards `indices.breaker.request.limit` (429).
- **Windows come after `WHERE`, `GROUP BY` and `HAVING`, and before `DISTINCT`, `ORDER BY` and `LIMIT`**, as the SQL standard has it.
- **With groups, the statement becomes one on the rows of a `SELECT` with the groups.** So a window can use an aggregate: `RANK() OVER (ORDER BY SUM(pay) DESC)`.
- **An aggregate with an order is of the rows up to this one, those equal to it included.** Without an order it is of the whole part. There are no frames
  (`ROWS BETWEEN …`), as in OpenSearch.
- **Without an `ORDER BY` of its own, the answer has the order of its last window**, as in OpenSearch.
- **`SELECT *, x`** shows the fields and then `x`.

## Differences that stay

- **`ORDER BY` and `LIMIT` change no number.** OpenSearch 3.10.1 hands both to the search before it counts: `SELECT id, COUNT(*) OVER () … LIMIT 2` says 2 there
  and the number of all rows here, and with `ORDER BY id DESC` its `ROW_NUMBER() OVER (ORDER BY id)` starts at the last id.
- A window inside an expression (`ROW_NUMBER() OVER (…) + 1`), in the `ORDER BY`, with `DISTINCT`, beside a `JOIN` or over an aggregate works. OpenSearch gives a
  500 or a 400.
- A window in a `WHERE`, `GROUP BY`, `HAVING` or `ON` is a 400 that says so. OpenSearch gives a 500.
- The same window twice, and `SELECT *, id`, show the column twice. OpenSearch refuses both.
- A variance can differ from OpenSearch's in the last digits.
- `_explain` does not explain a statement with a window, and `fetch_size` does not page it.
