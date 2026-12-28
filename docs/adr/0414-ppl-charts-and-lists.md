# 0414: PPL's charts and lists, and every value of a field

- Date: 2026-12-28
- Changes: [ADR 0046](0046-sql-queries.md), [ADR 0048](0048-ppl.md), [ADR 0408](0408-ppl-commands-on-rows.md)

## Context

Dashboards' PPL charts use `timechart`, `chart`, `bin` and `streamstats`, which Edgewit did not have. `expand`, `mvexpand`, `mvcombine` and `nomv` work
on lists, and there were hardly any: SQL and PPL showed the first value of a field with several, and one `nested` object of many. The rest was
lost without a word. OpenSearch 3.10.1 shows them all.

## Decision

- **A column has every value of its field.** `[3, 4]` stays a list, one value stays a value, and an empty list is `null`. A `nested` field is always a
  list, of the type `array` in PPL and `nested` in SQL. This changes answers, so it needs a new major version.
- **What computes takes the first value**, as before. OpenSearch answers a 400 or a 500 there. `top` and `rare` count each value.
- **`chart` and `timechart` are a `stats` and a pivot.** The search counts the groups, as for any `stats`. The pivot adds up the values of each
  column, keeps the 10 with the greatest sums, and puts the others under `OTHER` and those without a value under `NULL`.
- **`streamstats` goes through the rows once.** A window adds its rows up again for each row, so a wide one costs its width on every row. It ends when the
  search is cancelled.
- **`bin` works on the rows** and names the ranges as the plugin does: `10-20`, `10.0-12.5`, `0E0-100.0`.
- **`earliest` and `latest` go by `@timestamp`** unless they name a field. They work in `stats`, `eventstats` and `streamstats`, `row_number` in the last two.
- **Lists that commands take apart count towards `indices.breaker.request.limit`** (429).

## Differences that stay

- `streamstats` with a window and groups works beside object and `nested` fields, and with `dc` and `row_number`. OpenSearch answers a 500.
- `streamstats window=2 current=false reset_before=…` counts the row that starts a part for the next one. OpenSearch gives `null`.
- Groups by `span(n, 50)` in `streamstats` put -7 with -50. OpenSearch puts it with 0.
- `mvcombine` gives its rows in the order of the other columns. OpenSearch's order is that of a hash table.
- `expand` of an object, and `nomv` of a name that is not there, are a 400. OpenSearch passes them over.
- `bin o.a` keeps the object `o`. In OpenSearch it is gone.
- `chart … over o` groups by the values of an object. OpenSearch puts all under `null`.
- `timechart timefield=n` of a number is a 400. OpenSearch counts numbers in steps of 60,000.
- `chart limit=2 list(n) … by k` is a 400 with the reason, and so is a rate whose `span` has no unit. OpenSearch answers a 500.
- `per_second` and its like are rates only in `timechart`, as in OpenSearch.
- `percentile` and `first` in a chart keep the field's type, `int`. OpenSearch says `bigint`. What `expand` takes out of a list is a `bigint` where
  OpenSearch knows the `int` it came from.
- A path through several objects, such as `l.m.y`, shows the value of the first. OpenSearch shows the objects.
- A date whose format has no time is a `timestamp` at midnight. OpenSearch says `date`.

## Consequences

- Clients that read a column of a field with several values, or of a `nested` one, get lists.
- Next: the functions that make lists (`array`, `split`, `mvappend`), `patterns`, `spath`, `makeresults`, `convert`, `xyseries` and others.
