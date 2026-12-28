# 0447: Searches in brackets in the conditions of PPL

- Date: 2026-12-28
- Changes: [ADR 0409](0409-ppl-commands-that-read-several-searches.md), [ADR 0446](0446-settings-of-sql-and-ppl.md)

## Context

OpenSearch 3.10.1's PPL can ask another search in an expression: `k in [source=b | fields k]`, `(a, b) in […]`, `exists […]`, and `v < [source=b | stats count()]`.
The search in brackets may name fields of the rows around it. Edgewit had a 400 for all of these.

## Decision

- **A search that names no field around it is answered first** and stands in the expression as a constant. The search around it then looks the values up
  in its index, up to 65,536 of them. More are looked up in memory.
- **A search that does name one runs once, not once for each row.** It runs up to its first command with such a field. That command is mostly
  `where b.k = a.k`: its rows meet those around them by a hash table, as in a join. The commands after it run in memory on what a row met, once for
  all rows that met the same.
- **Conditions of the search's own go first.** Of `where b.k = a.k and w > 100`, the second half goes into the index.
- **Names mean the search's own fields first, then those around it.** The index or the alias before a name says which. One level out can be named, not
  two, as in OpenSearch.
- **They stand in `where`, `eval` and `count(eval(…))` of a `stats`.** Elsewhere they do not parse, as in OpenSearch.
- **A null leaves an `in` open**: neither it nor its `not` is met, if the search has a row. This is how OpenSearch answers, for several values too.
- **The user needs `indices:data/read/search` on every index named**, checked before the first search. The rows count towards
  `indices.breaker.request.limit`.
- **`plugins.ppl.subsearch.maxout` is 0 by default, which is no limit.** OpenSearch's default is 10,000: an `in` then looks among the first 10,000 rows
  and says nothing.

## Differences that stay

- Values of different number types are compared as numbers. OpenSearch finds no row for an `integer` and a `long`, such as `where b.w = a.v * 100`.
- A search for one value that has several rows is a 400 with the reason. OpenSearch answers a 500. For several columns, OpenSearch's 400 has no reason.
- `eval m = 1, c = [… | where l = m]`, `count(eval(exists […]))` with a field around it, and an own condition with a search beside one that names fields
  around it work. OpenSearch answers a 400 or a 500.
- After a command that names fields around it, a search in another that names fields of the first is a 400. OpenSearch answers a 500.
- `zz.l`, where nothing is called `zz`, is a 400. In brackets, OpenSearch reads it as the field `l` around them.
- `in (1, […])` works. OpenSearch cannot parse it.
- `_explain` refuses a query with such a search, as every query of several searches.

## Consequences

- `where user in [source=blocked | fields user]` takes one query where it took two and a list in between.
- A search that names fields around it without an `=` compares every row with every other: `where b.w > a.v` over two large indices is slow.
