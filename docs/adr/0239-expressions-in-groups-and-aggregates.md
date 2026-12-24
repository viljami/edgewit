# 0239. Expressions in the groups and aggregates of SQL and PPL

Status: accepted. Spec §5. Continues ADR 0238.

## Context

A `GROUP BY` of fields runs as a `composite` aggregation (ADR 0047). `GROUP BY date_format(ts, '%Y-%m')`, `sum(price * count)` and
`HAVING count(*) + 1 > 2` need values that no index has. OpenSearch sends them to each shard as scripts in the plugin's own language.

## Decision

- **One grammar.** An aggregate is a part of an expression, in `SELECT`, `HAVING` and `ORDER BY` (`sum(n) / count(*) + 1`), and in PPL's
  `stats`. A group is an expression. `FILTER(WHERE …)` takes a condition of ADR 0238.
- **The index counts what it can** (`sql::grouped::pushed`). An expression over fields with few values is the same for all documents with the
  same field values, so the search groups by the fields and Edgewit adds up the buckets that have the same key. A date is grouped by the
  unit its expression shows: `year(ts)` by days, `hour(ts)` by hours. This holds where the condition is a query, every aggregate reads a
  field, and the aggregate of two buckets can be added up; `count(DISTINCT …)` and percentiles cannot, unless each group is one bucket.
- **Missing values:** one search counts the documents that have all the fields, and one each combination of missing ones: two searches for one
  field, 16 for four. More than four fields are read from the hits. ADR 0244 replaces this by one search.
- **The rest is counted from the hits** (`sql::grouped::hits`), 1,000 at a time through a scroll, as in ADR 0238. Only the groups are kept, never
  the documents.
- **PPL:** an `eval`, `rename`, `fields` or `where` before `stats` is written into its groups and aggregates, so the index still counts them.
  After `head`, `sort`, `dedup` and the like, `stats` counts the rows that are left.
- **`span(field, step)`** groups numbers by a step and times by `ms`, `s`, `m`, `h`, `d`, `w`, `M`, `q` or `y`, from the same start as
  OpenSearch.

## Where Edgewit differs

- Groups come sorted by their keys. OpenSearch sorts some keys as text and leaves others, such as a span of several months, in any order.
- `ORDER BY count(*) * 2`, `GROUP BY t` and `GROUP BY length(t)` of a `text` field, `max(upper(k))` in SQL, a repeated aggregate, and `DISTINCT` beside
  `GROUP BY` work. OpenSearch answers them with an error.
- `count(null)` is 0, and `HAVING avg(f) IS NULL` finds the groups without a value. OpenSearch counts every row and finds none.
- `max` and `min` of a `text` field compare whole values.
- `sum(DISTINCT n)` is the sum of all values, as in OpenSearch.
- Not there: `percentiles`, `earliest`, `latest`, and `count` of several fields.

## Consequences

- An aggregate of an expression reads every document that the condition leaves. `max(n) * 2` does not; `max(n * 2)` does.
- The groups, and the values of a `count(DISTINCT …)` of an expression, are held in memory on the node that is asked.
