# 0179. Every built-in date format, from a table

Status: accepted. Spec §4 (mappings). Extends ADR 0075.

## Context

OpenSearch has 83 names for date formats, from `basic_date` to `year_month_day`. Edgewit read five of them, with code for
each, and refused a mapping with any other. ISO weeks had no pattern letters either.

## Decision

- **A table holds what each name writes and reads** (`date_format::table`), taken from OpenSearch's `DateFormatters` in a notation of
  one letter for each field with its least and most digits: `y4~10[-M2[-d2]]TH2:m2:s2Z`. The five hand-written readers are gone.
- **One engine reads names and patterns.** `java_time` now follows Java's `SignStyle`, `ResolverStyle`, fractions and zones, so that
  `strict_date` rolls February 31st over to March 2nd, `strict_date_hour` cuts it to the 29th, and `date_hour` refuses it.
- **`YYYY`, `w` and `e`** read and write ISO weeks in mappings. The ingest processors use `Locale.ENGLISH` and still refuse them.
- **`camelCase` names** (`strictDateOptionalTime`) mean the same as in OpenSearch.

## Checked

Of 1,108 texts read by 82 names, at the lower and at the upper end of a range, 182 of 90,856 answers differ from OpenSearch 3.10.1.
The compat tests repeat 82 of the texts for all 83 names.

## Consequences

- `strict_date_optional_time` reads what it did not: a year with a sign, a fraction after a comma, a time after a month, and a zone's
  name. So `-1000` in a field with the default format is the year 1000 BC, as in OpenSearch, and no longer a second before 1970.
  Indexed dates keep their value.
- The upper end of a range with `epoch_second` takes in its whole second, as in OpenSearch.
- **Documented divergences:** the upper end of a range takes an ISO date with a weekday (`2020-W06-3`, refused by OpenSearch).
  `rfc3339_lenient` reads both ends of a range alike, where OpenSearch takes `2020-2-3` at the upper one only. Two zones in a row
  (`+02:00Z`) and years whose milliseconds do not fit a `long` are refused. `date_time_no_millis` writes an offset where OpenSearch
  writes a zone's name. The `basic_` formats write years below 0 and above 9999, which are errors in OpenSearch.
