# 0485: Search terms in PPL

- Date: 2026-12-29
- Changes: [ADR 0048](0048-ppl.md), [ADR 0407](0407-full-text-functions-of-sql-and-ppl.md), [ADR 0402](0402-explanations-counts-and-settings-of-sql.md)

## Context

A PPL query may name words beside its source: `source=logs error status>=500 earliest=-1h`. OpenSearch 3.10.1 turns them into one
`query_string` query. Edgewit read a condition there, as `where` does: `source=logs status >= 500` worked, `source=logs error` was a
syntax error, and the same words meant different things in the two. Of its commands, `explain` and `rest` were missing.

## Decision

- **What stands beside `source=`, before or after it, is OpenSearch's query string**, with the same text, escapes included. `error` looks in every
  field, or in those of `index.query.default_field`. `field=value`, `!=`, `<`, `<=`, `>`, `>=` and `in (…)` ask one field.
- **The last `source=` names the indices** when a search has several, as in OpenSearch. An earlier one is a condition on a field called
  `source`: `source=nowhere source=logs` reads `logs`.
- **`not` binds first, then `or`, then `and`**, as in OpenSearch: `a or b and c` is `(a or b) and c`. Words side by side are joined
  by `and`.
- **`*` is a wildcard**, and `?` in quotes (`k="al?ha"`); both work in quotes only for `keyword` fields. Quotes make a phrase in a `text` field.
- **`earliest=` and `latest=` limit `@timestamp`**: `now`, `-1d`, `-1d@d` (a day back, from its start), `@w1` (Monday), `@q`, seconds since
  1970, or a date.
- **`explain [standard] <query>`** answers what `_plugins/_ppl/_explain` answers. The modes `simple`, `cost` and `extended` stay a 400 there and here.
- **`rest '/_cluster/health'`** starts a query with the health of the cluster as a text in the column `response`, asked with the caller's rights.
  OpenSearch lets a query ask this one API; its arguments are `local` and `count`.

## Differences that stay

- A time that cannot be read (`earliest=foo`, `earliest=1x`) is a 400. OpenSearch searches for the text as a date, and finds nothing
  or answers a 500.
- A word that its parser cannot place (`-error`, `+error`, `error;`) is a 400. OpenSearch leaves out what it does not understand and
  runs the rest.
- `d=-1`, `user@example.com`, `10.0.0.1`, `"AND"`, `k=""` and terms on an alias find their documents. OpenSearch answers a 400 or a 500, or finds others.
- Words such as `by` and `end`, which are keywords of its grammar, can be searched for without quotes. `and`, `or`, `not`, `xor`, `in`, `is` and
  `null` need them.
- `_plugins/_ppl/_explain` and `explain` show Edgewit's operators (ADR 0402).

## Not chosen

- Reading a condition where it looks like one, and words otherwise. `status = 500 or level = 'a' and x = 1` would group in one way
  in Edgewit and another in OpenSearch, and find other documents without a word.

## Consequences

- **Breaking.** `source=logs n + 1 > 2`, `source=logs length(k) > 3`, `is null`, `like` and `between` belong in `| where`.
  Most of them are a 400 now, but `n between 1 and 3` searches for the words `n`, `between`, `1` and `3`, and `a = b` for the text `b`, as in OpenSearch. `a = 1 or b = 2 and c = 3` groups the other way. `!=` also finds no document without the field, as before.
- Edgewit has every command of OpenSearch 3.10.1's PPL.
- A saved query or a monitor with such a condition has to be changed; the upgrade page has the table.
