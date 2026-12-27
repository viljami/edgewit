# 0409: PPL commands that read several searches

- Date: 2026-12-28
- Changes: [ADR 0048](0048-ppl.md), [ADR 0408](0408-ppl-commands-on-rows.md)

## Context

Seven commands of OpenSearch 3.10.1's PPL bring in rows of another search: `append`, `appendcol`, `appendpipe`, `join`, `lookup`, `multisearch`
and `union`. Behind the first command that a search cannot take, Edgewit's PPL read only the first 10,000 documents. A `dedup` or a join over more
would have been wrong without saying so.

## Decision

- **A search in brackets is a query of its own.** It runs as the caller, with its own leading commands in its search, and its rows go into the command.
  Searches run one after another.
- **The user needs `indices:data/read/search` on every index named**, also inside brackets. It is checked before the first search.
- **Rows meet by a hash table** on the two sides of each `=` of the condition. The rest of the condition is computed on each pair. A missing value meets
  nothing. The rows keep the order of the first search.
- **A query reads as many rows as its commands need.** Commands that go row by row run on each page of 1,000 hits, and `head` stops the reading. `dedup`,
  `join`, `eventstats` and others that need all rows get all, whatever their number. The answer of a query with rows of several searches ends at
  10,000 rows, the default of `plugins.query.size_limit`.
- **Memory is the limit.** The rows kept count towards `indices.breaker.request.limit` (429). OpenSearch cuts the right side of a join at 50,000 rows without a
  word.
- **A name may have its table before it**: the index (`access.host`), the alias of `source=access as a`, or those of a join (`left=l right=r`).
- **Columns with one name must have one type** in `append`, `appendpipe` and `multisearch`, with the plugin's 400. `union` finds the type that holds both.
- **`right`, `full` and `cross` joins are refused** with the plugin's words. OpenSearch refuses them unless `plugins.calcite.all_join_types.allowed` is
  set, a setting that Edgewit does not have.
- **Searches may be 20 levels deep in each other**, so that a query cannot use up the stack.

## Differences that stay

- `join` and `lookup` keep the order of the first search. OpenSearch gives the rows in the order of the values they meet by.
- `union` of a whole number and a fraction keeps a missing value `null`. OpenSearch turns it into 0.0.
- `append [sort …]` keeps the order inside the brackets where OpenSearch drops it.
- `append [| union a, b]` has the rows of both. OpenSearch loses those of the first.
- A text column takes a text constant. OpenSearch refuses `CHAR` beside `VARCHAR`, and names a fraction `DECIMAL` where Edgewit says `DOUBLE`.
- Two joins by values of different types, a text and a number, find nothing, and `appendcol override=true` puts a text in the place of a number.
  OpenSearch answers a 500 to both.
- The options of `join` may come in any order. `hint.left` and `hint.right`, which are for Spark, do not parse.
- `fields l.a, a` shows the column once. OpenSearch shows it twice, as `a` and `a0`.
- Both searches of a join may start with `multisearch` or `union`.
- `_explain` refuses a query with more than one search.

## Consequences

- `source=logs | dedup host` is right on any number of documents, and slower on many: it reads them all.
- The answer of a query that keeps more rows than the memory allows is a 429 where it was the answer over the first 10,000 documents.
- `streamstats`, `bin`, `timechart`, `patterns`, `spath`, `expand` and others are the next milestone.
