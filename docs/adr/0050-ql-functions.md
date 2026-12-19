# 0050. SQL and PPL functions

Status: accepted. Spec §5. Follows ADR 0046, ADR 0048 and ADR 0049.

## Context

SQL statements and PPL pipelines compute values as often as they read fields: `upper(host)`, `bytes / 1024`,
`eval ratio = errors / total`. PPL also reduces rows with `dedup`, `top` and `rare`. Edgewit's SQL read only fields
and aggregates (ADR 0046, ADR 0047), and its PPL refused these commands (ADR 0048). This is the second half of
milestone 4 of SQL and PPL, and its last.
<https://docs.opensearch.org/3.10/search-plugins/sql/functions/>

## Decision

3.11.0 adds one expression module for both languages, run on the rows a search returns:

- **Expressions:** fields, numbers, strings, `true`/`false`, `-x`, `+ - * / %`, comparisons, and the functions
  `upper`, `lower`, `trim`, `ltrim`, `rtrim`, `length`, `concat`, `substring`/`substr`, `abs`, `ceil`/`ceiling`,
  `floor`, `round`, `sqrt`, `pow`/`power`, `mod`, `if`, `ifnull`, `isnull` and `isnotnull`. `null` in gives `null`
  out; whole numbers divide whole; a division by zero is `null`.
- **Types as the plugin gives them,** which differ by language: SQL keeps the wider operand type (`integer + integer`
  is an `integer`) and makes `ceil`, `floor` and `round` of a whole number `long`; PPL makes `+`, `-` and `*` of whole
  numbers a `bigint` and keeps the operand's type for `ceil`, `floor` and `round`. SQL's `mod` takes the divisor's
  sign, PPL's the dividend's.
- **SQL:** a column may be an expression, named as written (`n + 1`, `concat(k, "x")`) with its alias. A function
  given the wrong arguments is the plugin's `ExpressionEvaluationException` with its message, and an unknown one its
  `UnsupportedOperationException`. Cursors (ADR 0049) page expression columns too.
- **PPL `eval f = expr, ...`:** each value in order, so a later one may read an earlier one; a new field is shown
  last and an existing one keeps its place. A number function of a string is `null`, as in PPL; an unknown function
  is a syntax error at its `(`.
- **PPL `dedup [n] fields [keepempty=true] [consecutive=true]`:** the first `n` rows of each combination of values;
  rows missing one go unless `keepempty`. Without a `sort` before it, the rows come ordered by those values, as the
  plugin's aggregation answers them; after a `sort`, in that order.
- **PPL `top [n] fields [by fields]` and `rare`:** the `n` (10 by default) most or least common combinations in each
  group, with a `count` (`bigint`) column after the groups and fields; groups by value with `null` first, ties by
  value with `null` last.

## Consequences

- **Not yet:** expressions in `WHERE`, `GROUP BY` or `ORDER BY`, beside aggregates, or inside an aggregate, which
  answer "not supported by Edgewit yet"; date, condition (`case`) and other functions; `top` and `rare` options such
  as `showcount`, which the plugin's grammar refuses too.
- **Documented divergences:** SQL answers `-n`, which the plugin's legacy parser refuses; PPL's `concat` of a number
  is a 400 where the plugin fails with a 500; errors lack PPL's `code` and `context`.
- With this, the four milestones of SQL and PPL are done. SQL and PPL in a cluster remain.
