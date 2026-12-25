# 0261. Queries as Lucene shows them

Status: accepted. Spec §4. Amends ADR 0045.

## Context

`_validate/query?explain=true` shows how an index reads a query. Of 267 queries compared with OpenSearch 3.10.1, Edgewit showed about 150 alike. `multi_match` was only its name, a date stood as it was written rather than as the milliseconds searched, and a query on a field that does not exist looked like any other. That is what people ask this API for.

## Decision

- **Numbers, dates, addresses and booleans** (`describe/points.rs`) are shown with the bounds that Lucene searches: whole, closed, dates in milliseconds or nanoseconds, a `scaled_float` in its steps. The part for doc values has the number that sorts there. A field without doc values, or with `index: false`, shows only the part it has. The values of a `terms` query stand in the order of Lucene's `LongHashSet`.
- **A field that is not there** is named: `MatchNoDocsQuery("unmapped fields [title]")`. So is a value that a lenient query cannot read.
- **`multi_match`** shows the query on each field, and `cross_fields` its blended words.
- `exists`, `_id`, `wildcard` fields, phrases on `match_only_text`, an empty `bool` and one with only `must_not` follow OpenSearch too.
- `rewrite=true` and `all_shards=true` show the query without `explain`, as in OpenSearch.
- **`_explain`** names the part of such a query that looks at one document (`Approximate(price:[1 TO 5])`, `*:*`), and says why nothing matches: `unmapped fields [title]`, `no matching term`, `no matching phrase`.

The texts are checked against answers recorded on OpenSearch (`compat/queries_shown.rs`).

## Where Edgewit differs

- OpenSearch rewrites some queries by what the index holds: a date range that covers every document becomes `FieldExistsQuery`. Edgewit shows the range. With `rewrite=true` it shows the query as built.
- Queries that ignore case are shown by their pattern, not by Lucene's `AutomatonQuery`. Geo queries are shown by their field, and the functions of a `function_score` as `{}` instead of a Java address.
- `terms` on an `ip` field with a network among the values lists the values, and Lucene's doc values part with several addresses, which has raw bytes in OpenSearch, lists them like the others.
- In `_explain`, a `bool` that does not match is shown as a query, without the clause that failed.
