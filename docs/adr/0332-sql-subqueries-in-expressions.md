# 0332. SQL's subqueries in expressions

Status: accepted. Spec §5. Continues ADR 0331.

## Context

`WHERE dept IN (SELECT ...)`, `EXISTS (SELECT ...)` and `pay > (SELECT avg(pay) ...)` were parser errors. OpenSearch 3.10.1 answers `IN (SELECT ...)` by joining, and a 500 for `NOT IN`, for `EXISTS` without a nested field and for a `SELECT` in the place of a value.

## Decision

- **A subquery may stand wherever an expression may:** in the columns, `WHERE`, `ON`, `GROUP BY`, `HAVING` and `ORDER BY`, and in a subquery.
- **It is answered first, once, and becomes constants** (`sql::subquery`). The rest of the statement then runs as if they were written in it: an index looks for the values of `IN`, a range for the one of `>`. The inner statement reads no more than tells the answer: one row for `EXISTS`, two for a value, each value once for `IN`.
- **A value keeps its type.** A `max(ts)` is a timestamp, shown and compared as one. No row is `NULL`.
- **`NULL` among the values of an `IN` is left out.** In SQL one `NULL` makes `NOT IN` find nothing, which is rarely meant, and our `NOT` of a missing value holds already (ADR 0238).
- **An `IN` takes 65,536 values,** as many as a search takes in a `terms`. More is a 400 that names `JOIN`. More than 16 constants of one type are looked up in a hash table where rows are compared, in a written list too. More than 500 dates are compared on the rows, as each is a clause of the query.
- **A subquery that names a field of the statement around it is refused** as an unknown field. It would run once for each row. A join says the same and reads each index once.
- **Permissions and memory** are those of ADR 0331. The indices of every subquery are checked before any is read, and the answers count as `subquery`.

## Consequences

- `EXISTS` without a reference to the statement around it is true or false for all rows. Whether a row has a match in another index is a question for a join.
- `fetch_size` is ignored with a subquery: a later page would have to ask it again, and might get another answer.
- **Documented divergences:** what OpenSearch refuses works; a column is named as in any other statement (`name`, not `emp_0.name`).
