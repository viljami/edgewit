# 0238. Expressions in the conditions and orders of SQL and PPL

Status: accepted. Spec §5. Continues ADR 0236.

## Context

ADR 0236 computes the columns of a `SELECT` after the search. `WHERE year(ts) = 2024` and `ORDER BY abs(n)` decide which documents are
found and which come first, so they cannot wait until then. OpenSearch sends such a condition to every shard as a script in the plugin's own
language, and sorts in the plugin. Edgewit has no such script in its search, and one would be a second evaluator beside that of ADR 0236.

## Decision

- **One grammar.** `WHERE` and PPL's `where` read the expressions of ADR 0236. The conditions of ADR 0046 and 0048 are among them.
- **What the index knows becomes a query.** The parts that `AND` joins are looked at one by one (`sql::filter`). A field compared with a
  constant, `IN`, `BETWEEN`, `LIKE`, `IS NULL`, a boolean field, and any `AND`, `OR` and `NOT` of these is a query. A constant may be
  computed: `ts > date_sub(now(), INTERVAL 1 DAY)` is a `range`.
- **The rest is computed on each hit** that the queries leave (`sql::scan`). The node that is asked goes through them with a scroll, 1,000 at a
  time, keeps the rows the statement can still answer, and closes the scroll. Without a computed order it stops as soon as it has the
  rows of `LIMIT` and `OFFSET`.
- **A computed order** sorts on that node too. It keeps at most twice the rows asked for.
- **`NOT`** follows the language: in SQL it holds wherever its condition does not, also for a missing field; in PPL `NOT` of a missing value
  is missing, and the document is no answer.
- **Dates:** a text compared with a date field is an instant, as in OpenSearch: `ts <= '2024-01-31'` ends at midnight at the start of the 31st.
  Before, Edgewit read it as the whole day. A text that is no date and time, such as `2024` or `now-1d`, is read by the field's format.
- **`LIKE` on a `text` field** compares the whole text: with its `keyword` multi-field, else on each hit. Before, it compared single words.
- **Names:** a field may carry the name or the alias of its index (`e.k`), and `GROUP BY` and `ORDER BY` take a column's alias or place.
  `DISTINCT` of fields groups by them.

## Where Edgewit differs

- `WHERE b`, `WHERE NOT b` and `WHERE b AND n > 1` go by the boolean field `b`. OpenSearch's SQL finds every row, or answers 400.
- `isnotnull(f)` works in `WHERE`, `ORDER BY -n` in SQL, `NOT LIKE` in PPL.
- `k = 5` on a `keyword` field compares with the text `5`, and `n = NULL` finds nothing. Both are a 400 in OpenSearch's SQL.
- A value that the field cannot have, `n = 'x'`, is a 400 with a search's reason, in PPL too, where OpenSearch finds nothing.
- A statement whose condition or order is computed answers all its rows at once: `fetch_size` gives no cursor.

## Consequences

- A computed condition alone reads every document of the index. Beside `ts > '2024-06-01'` it reads those since June.
- `GROUP BY`, `HAVING` and aggregates of expressions, and a computed condition beside a group, are the next step.
