# 0236. Expressions in SQL and PPL

Status: accepted. Spec §5. Continues ADR 0050.

## Context

ADR 0050 gave a column of `SELECT`, and PPL's `eval`, 18 functions on numbers and strings. A statement that a dashboard or a report
sends asks for more: the month of a date, `CASE`, `CAST`, `date_add(ts, interval 1 day)`. OpenSearch computes
SQL with one engine and PPL with another (Apache Calcite), and the two differ in types, errors and values.

## Decision

- **One expression for both languages.** It is read (`parse`), typed on the index's fields (`bind`) and computed on a row (`evaluate`).
  Where the languages differ, the dialect decides at that place.
- **A function is a line of a table:** its names, its signatures as the plugin's errors list them, the type it gives and how it is computed.
  The signatures choose the types that arguments are turned into, as the plugin does (the nearest wins, the first of several), and
  the error for arguments that meet none is made of the same text.
- **Types** are those of fields and four that no field has: a date, a time of day, an interval and that of `NULL`. A `date` field is a
  `timestamp`.
- **Dates** are read as the plugin reads them: `yyyy-MM-dd[ HH:mm[:ss[.f]]]`, ISO 8601 for a timestamp, and numbers such as `20240131` where a
  function takes them. A row's dates are UTC, and `now()` is one instant for a whole statement.
- **Mathematics** is computed with `libm`, a port of the C library, so that one statement gives the same digits on every processor.
- **`SELECT` without `FROM`** computes one row and needs the permission to use SQL only.
- **How it was checked:** 530 expressions on five documents were sent to OpenSearch 3.10.1 and to Edgewit in both languages, `week`,
  `yearweek`, `date_format`, `extract`, `date_add` and `timestampdiff` with 10,960 more pairs of dates and modes. All answers agree but those below.

## Where Edgewit differs

- **SQL:** `IS NULL` and `isnull` are true for a missing field (false in OpenSearch); `timestampdiff` is a `long` (OpenSearch says `timestamp` and
  shows a number); `coalesce`, `isnotnull`, `XOR`, `-n` and a `CASE` of whole numbers and fractions work, which the plugin refuses.
- **PPL:** `DATE '2024-01-31'` is a `date` (a string in OpenSearch); numbers are compared with fractions without cutting these off;
  `addtime` and `subtime` take text; an interval's count may be a field. Errors list a function's signatures in SQL's order and form.
- **Both:** a whole number that overflows is a 400 (500 in OpenSearch), a result that is not finite is `null`, `str_to_date` reads an hour of
  the afternoon with `%p`, and `ascii` of a character outside the basic plane is its first UTF-16 unit.

## Consequences

- Rows are computed after the search, so a condition or a group of an expression is the next step: `WHERE upper(k) = 'A'` and
  `GROUP BY year(ts)` still answer "not supported by Edgewit yet".
- Missing functions: relevance (`match`, `query_string`, …), JSON, collections, cryptography, IP addresses and geometry.
