# 0077. Date and numeric detection

Status: accepted. Spec §4 (mappings). Builds on ADR 0026 (dynamic mapping), ADR 0038 (`dynamic: true` by default)
and ADR 0075 (Java date patterns). Second milestone of "mappings that tune themselves".

## Context

`dynamic: true` typed a new string as a `date` when it parsed as `strict_date_optional_time` and had a `-`, and as
`text` otherwise. OpenSearch also has a second default date format (`yyyy/MM/dd HH:mm:ss||yyyy/MM/dd||epoch_millis`),
lets a mapping turn date detection off or replace its formats, and can map numbers sent as strings
(`numeric_detection`). Clients written for OpenSearch set these, and numeric detection makes a first try with
untyped data quicker.

## Decision

- **OpenSearch's rule, from its `DocumentParser`.** A string Java reads as a long is a `long` with
  `numeric_detection`; else one it reads as a double is a `float`; else, if it is no number at all and
  `date_detection` is on, a `date` in the first `dynamic_date_formats` entry that reads it; else `text` with a
  `keyword` subfield. "No number at all" replaces the `-` rule, so `2025` stays text and `2025-05` is a date, as in
  OpenSearch.
- **Defaults stay OpenSearch's**: `date_detection: true`, `numeric_detection: false` (the user chose to keep exact
  types by default), and both default date formats. A detected date in the second format gets that `format` and a
  `print_format` of its first part; one in `strict_date_optional_time` is a plain `date`.
- **Java's number syntax**, in a new `java_number` module: `Long.parseLong` and `Double.parseDouble` (whitespace,
  `d`/`f` suffixes, `NaN`, `Infinity`). Numeric fields now coerce strings with it too, so `"5d"` fits a `float`
  field, as in OpenSearch.
- **Settings are kept and shown only when given**, merge on `PUT _mapping`, and are read with OpenSearch's checks
  and messages: booleans or `"true"`/`"false"`, `dynamic_date_formats` as an array, one format or `none`, its older
  name `date_formats`, no `epoch_` formats. `print_format` on a date field is accepted, kept and shown.
- **A refused document maps nothing.** The new fields are checked against the document before they are mapped, so
  `"Infinity"` in a detected `float` leaves the mappings as they were, as in OpenSearch. This also holds for every
  other dynamic mapping.

## Consequences

- Turning numeric detection on for every new index is one index template with `"mappings": {"numeric_detection":
  true}` and `index_patterns: ["*"]`; the mappings guide shows it.
- `print_format` is shown but dates are written in the first part of `format`, which is what detection gives.
- Dynamic templates (the next milestone) will hook into the same place: each detected type is also a
  `match_mapping_type`.
