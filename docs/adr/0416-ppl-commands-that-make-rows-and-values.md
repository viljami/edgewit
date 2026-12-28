# 0416: PPL's commands that make rows and values

- Date: 2026-12-28
- Changes: [ADR 0408](0408-ppl-commands-on-rows.md), [ADR 0414](0414-ppl-charts-and-lists.md)

## Context

Nine commands of OpenSearch 3.10.1 were left out: `makeresults`, `convert`, `fieldformat`, `spath`, `foreach`, `xyseries`, `timewrap`, `describe` and
`show datasources`, and with them `patterns` and `graphlookup`, which need an algorithm of their own.

## Decision

- **`makeresults` and `describe` start a query without an index.** They read nothing but the text of the query and the mappings. `describe` needs
  `indices:admin/mappings/get` on the index, as SQL's `DESCRIBE` does.
- **`convert` and `fieldformat` are computed row by row**, so a page of documents goes through them without the others in memory.
- **`spath` without a path keeps an object of the values by their paths.** `o.user.name` after it reads the value `user.name` of `o`. With a path it is an
  `eval` of `json_extract`.
- **`foreach` writes out its `eval` for each field**, with `<<FIELD>>`, `<<MATCHSTR>>` and `<<MATCHSEG1>>` replaced, before anything is computed. For lists and
  JSON lists it computes the `eval` once for each value.
- **`timewrap` lays its periods over one another at the end of the query.** The commands after it still see a row for each time of each period, so
  `head 2` keeps two of those, as in OpenSearch. A command that brings rows of another search sees the finished table.
- **The periods are named from an end**: that of the first `where` on `@timestamp` or `timestamp`, such as `@timestamp < '2026-12-28 00:00:00'`, or now.
- **A wide answer of few rows counts its empty cells** towards `indices.breaker.request.limit` (429), because `timewrap 1s` can make a column for each row.

## Differences that stay

- Missing values of `makeresults` are `null`. OpenSearch gives 0 and `false`, and answers a 400 for a column without any value.
- `makeresults format=json data='[{}]'` gives a row with the time. OpenSearch shows a column `ZERO`.
- `makeresults` stands at the start of a query only, not in the brackets of `append` or `join`: OpenSearch's grammar refuses it there too.
- Whole numbers above 64 bits in a JSON text can differ in the last digit.
- `describe` shows the cluster's own name, and a missing index is a 404, not a 500.
- `foreach "id"` with quotes means the field `id`. OpenSearch finds none.
- `timewrap` answers a 400 with the reason where the first column has no times or the span is 0, a 500 in OpenSearch. An empty result does not show
  `__base_offset__` and `__period__`, and neither does a second `timewrap`. `append` after it works.
- `time_format` of `timewrap` is read and has no effect, as in OpenSearch.
- A missing field is `Field [x] not found.`, without the list of the fields there are.

## Consequences

- Of PPL's commands, `patterns` and `graphlookup` are left, and those that start machine learning (`ml`, `kmeans`, `ad`).
