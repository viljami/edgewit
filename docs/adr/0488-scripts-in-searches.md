# 0488: Scripts in searches

- Date: 2026-12-30
- Changes: [ADR 0187](0187-vector-search.md), whose `script_score` ran `knn_score` only, [ADR 0230](0230-more-ways-to-sort-and-match.md), whose `terms_set` had a small language of its own, and [ADR 0486](0486-scripts-in-painless.md) and [ADR 0487](0487-scripts-in-pipelines.md), whose scripts had no dates

## Context

Painless ran in updates, copies and pipelines. A search with a script was a 400, though rankings and tables of dashboards use
them: a score that weighs age against words, an order by a computed value, a column made of two fields.

## Decision

- **Scripts run in six more contexts**: the query `script` (`filter`), `script_score` as a query and as a function (`score`), `sort` by `_script`
  (`number_sort`, `string_sort`), `script_fields` (`field`), also in `top_hits` and `inner_hits`, and `terms_set` (`terms_set`). `_execute` runs `filter` and `score` on an index and a
  document that is in no index.
- **`doc['field']` reads the columns** that sorts and aggregations read, opened once per segment and script. `params._source` is read from the store when a script first
  asks for it, once per document. `params._fields` reads stored fields.
- **A `script` query is asked last.** In a `bool` it sees only the documents that the other clauses leave, as in Lucene, whose scripts are the costly half
  of a two-phase query. A script that fails on a document without the field is safe behind an `exists`.
- **A failure ends the search** with OpenSearch's `script_exception`, wherever the script is. Scorers have no way to give an error back, so the first one is kept beside the signal that stops
  a search, and is its answer.
- **Dates are `java.time`**: 241 scripts about them, and 48 about zones and patterns, have OpenSearch's answers as tests. The calendar is Edgewit's own and small. Zones and
  patterns are those that date fields and aggregations use, which the language asks for through `Limits::help`.
- **`doc['at'].value` is a `ZonedDateTime`**, `doc['big'].value` of an `unsigned_long` a `BigInteger`.
- **The functions of scores are there**: `saturation`, `sigmoid`, `randomScore`, the nine `decay…`, `termFreq`, `totalTermFreq`, `sumTotalTermFreq`, and `explanation.set`.
- **A search with `now()` or a random number in a script is not kept** in the request cache.
- **Limits are those of ADR 0486**, for each document. The search has its `timeout` and can be cancelled between two documents.
  `index.max_script_fields` (32) holds, and `search.allow_expensive_queries: false` refuses `script` and `script_score`.

## Users who may not see everything

- **A script never runs on a document that a role hides.** Lucene scores documents in windows, before the role's filter has left any out, and an error would tell that a hidden
  document is there, and with a condition in the script, what is in it. The documents of the role are found first, and a script gives "no match" for any other.
- **On objects of a `nested` field, scripts of such a user are a 403**: which documents objects belong to is not known at that place yet.
- **`doc` and `params._source` have no hidden fields** (`fls`).
- **A user with masked fields gets a 403 for every script**, as for `script_fields` before (ADR 0247). `doc['card'].value` would be the real number.
- **The query of a role may have a script itself**, which reads every field.

## Differences that stay

- `doc['n'].get(7)` names the number of values in `out of bounds for length 1`. OpenSearch names the length of an array it reuses, and answers `false` for a boolean.
- `randomScore` without a field gives other numbers, since it counts documents in the order they are stored.
- `null` as a `script` is a 400. It ends an OpenSearch 3.10.1 node.
- `script_fields: {"a": {}}` is a 400 that names what is missing, instead of a 500 without a reason.
- A value that no JSON has is a 400 with the shard's name around it; OpenSearch leaves the shard out.
- A number over 64 bits prints as a double, `doc` of a `long_range` is refused, and `z` in a pattern writes `GMT+02:00` for `EET`.
- Not there: `Year`, `YearMonth`, `MonthDay`, `OffsetTime`, `Clock`, `DateTimeFormatterBuilder`, `ValueRange`, other calendars, `BigDecimal` and `java.text`; reading with
  `BASIC_ISO_DATE`, `ISO_ORDINAL_DATE`, `ISO_WEEK_DATE`, `ISO_OFFSET_DATE`, `ISO_OFFSET_TIME` and `RFC_1123_DATE_TIME`, which write.
- The vectors of `knn_vector` fields and their functions (`l2Squared`, `cosineSimilarity`, …) are not in `doc`. `knn_score` ranks by them.
- A `script` in the filter of an `intervals` query is refused, and so is `derived`.

## Not chosen

- **Compiling scripts to machine code**, as OpenSearch compiles them to Java's: a compiler such as Cranelift adds megabytes to an image of 32, and a script on 100,000
  documents takes 0.1 to 0.2 s without: 100,000 documents took 104 ms for `_score * doc['n'].value` on 4 cores, where the query alone took 5 ms.
- **Running scripts of a `should` clause only on documents that matter for the best hits**: a script has no highest score to compare with.
