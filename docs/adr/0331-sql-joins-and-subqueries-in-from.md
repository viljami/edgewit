# 0331. SQL's `JOIN`, and a `SELECT` in the `FROM`

Status: accepted. Spec §5. Continues ADR 0046, 0238, 0239 and 0330.

## Context

`JOIN` and subqueries were parser errors. OpenSearch 3.10.1's SQL plugin runs them with its older engine, apart from the one for other statements. We asked it 80 of them. An inner or left join of two indices on an `=`, and a `SELECT` from a `SELECT`, answer as SQL says. Much else does not, and mostly without saying so:

- `RIGHT` and `FULL JOIN` answer the rows of an inner join.
- The `WHERE` of a `LEFT JOIN` applies before the join, so `WHERE d.title IS NULL` answers every row with a `NULL`.
- An `=` between a number and a keyword matches nothing, and a field that does not exist is a column of `NULL`.
- Tables with a comma between them answer `NULL`s or an error. Three tables, an `ON` with a function, `GROUP BY`, `DISTINCT` and aggregates over a join, and an order by both tables are errors.

Copying this would give wrong numbers to people who read them as SQL.

## Decision

- **Where OpenSearch answers as SQL says, Edgewit answers the same:** the rows, the names of the columns (`e.name` by its alias, `logs_0.name` without one, `*` as all of the first table, then of the next) and an ambiguous name's error. Where it does not, Edgewit follows SQL.
- **A join takes what a statement takes.** `INNER`, `LEFT`, `RIGHT`, `FULL` and `CROSS JOIN` and commas, any number of tables, each an index expression or a `SELECT` in parentheses; expressions in the `ON`; and over the joined rows `WHERE`, `GROUP BY`, `HAVING`, `DISTINCT`, aggregates and `ORDER BY`, with the code that one index has.
- **A `SELECT` from a `SELECT` becomes one statement** where the inner one has no groups, `LIMIT` or join (`parser::fold`). The index then answers it as if it were written so. In other cases the inner rows are read first.
- **The node that is asked joins** (`sql::join`). It reads the tables one after another through scrolls, only the fields that the statement names. A condition on one table goes to its index. The rows of a table are kept once, in a hash table by their side of each `=`; a joined row is a list of 4-byte places. Without an `=` every pair is tried.
- **The rows read so far narrow the next table.** When their side of an `=` has at most 10,000 different values and the other side is a keyword or whole number that every index of the table has indexed, the next search asks for these values only. Not so for a masked field, by which a search finds nothing, and for values that `ignore_above` leaves out. A `WHERE` on the first table therefore saves reading the second.
- **Memory** counts as in ADR 0330, as `JOIN`: rows, hash table, places and orders. Past the limit it is a 429. A statement whose client went away stops.
- **Permissions:** the user needs `indices:data/read/search` on every index that the statement names, at any depth, and each table is read with the user's document and field restrictions and masks.

## Rejected

- *OpenSearch's answers everywhere.* A `FULL JOIN` that is an inner join has no user who wants it.
- *Joining on the shards.* Rows that match can be on any shard, so each would need the other table. One node with a limit does what a node of this size can.
- *An engine for queries such as DataFusion.* It would be the largest part of the image, with memory and types of its own.

## Consequences

- The table with the fewest rows after its conditions belongs first.
- A joined answer has at most 10,000 rows, as any other. The rows of an inner `SELECT` have no such limit but memory.
- `fetch_size` is ignored with a join and with inner rows that are read first: the rows come at once, as in OpenSearch.
- **Documented divergences,** besides those above: columns come in the order written, where OpenSearch answers those of the first table first; an unknown field is a 400; types that do not compare are a 400, as in a `WHERE`; dates show as in other statements, without `.000`; a joined `SELECT` needs an alias; `USING` and `NATURAL` are parser errors.
- Not yet: subqueries in a `WHERE` and among the columns.
