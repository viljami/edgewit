# 0407: Full-text functions of SQL and PPL

- Date: 2026-12-27
- Changes: [ADR 0046](0046-sql-queries.md), [ADR 0048](0048-ppl.md), [ADR 0238](0238-expressions-in-conditions-and-orders.md)

## Context

SQL and PPL could compare a text and match it with `LIKE`, and could not search it. OpenSearch's SQL plugin has nine functions that are
queries of the search, a score that a statement can read and order by, and `highlight`.

## Decision

- **A full-text function is an expression of its own kind** (`Expr::FullText`). Where a condition is a query, the function becomes the query
  of its name, with the parameters written and no others: the defaults of the plugin are those of the queries.
- **The parameters, their values and their errors are the plugin's**: a parameter of another function is a 400, one that no function has does
  not parse, a value out of its range is the plugin's 500 with its text.
- **Beside a condition that is computed, a hit tells what finds it.** For `match(t, 'fox') OR upper(k) = 'A'` the search has the function as a
  named query beside the condition, and each hit's `matched_queries` stand for the function while the rest is computed. The same serves
  an aggregate's `FILTER(WHERE …)` that is counted from the hits.
- **`_score` is a column.** SQL has it where the statement orders by it or has `score(…)`, else it is `NULL`, and the rows come in the order of the
  documents, as in OpenSearch. PPL's rows with a full-text function come with the best score first.
- **In PPL a full-text `where` reaches the search from behind `fields`, `eval`, `rename` and `sort`**, whose names stand for those of the
  index. Behind any other command it is OpenSearch's error that the function cannot be pushed down.
- **`highlight` asks the search to highlight** its field or pattern, and its column is what the hit has.

## Differences that stay

- A document that only a computed condition finds, beside a full-text function and an `OR`, has a score of 0, and in PPL comes last.
  OpenSearch gives it 1, because its script is a query.
- `head 2 | where match(…)` in PPL is an error. OpenSearch passes over the order of the two commands and searches first.
- A subquery's rows are searched where the condition goes to the index (`SELECT … FROM (SELECT …) WHERE match(…)`), and `match(…) = true` and a
  sub-field such as `title.raw` work. OpenSearch answers errors.
- `match_phrase(field='t', query='…')` finds nothing in OpenSearch, whatever the text. Here it does not parse.
- PPL answers a wrong value of a parameter with SQL's reason. OpenSearch's says that its engine is defective.
- `_maxscore`, `_sort` and `_routing` are not columns.
- Search terms after PPL's `source=`, such as `source=logs error`, are not there yet (since 35.0.0 they are, [ADR 0485](0485-search-terms-in-ppl.md)).

## Consequences

- An index field cannot be called `_score`, so no statement changes its meaning.
- The names of the hidden queries and of the highlighted parts have a space in them, and stand in a source beside its fields.
- `SELECT *` on up to six fields, and a field that PPL's `eval` replaces, now show their columns in OpenSearch's order. Clients that read
  columns by place see another order.
