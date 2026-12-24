# 0180. `date_nanos`

Status: accepted. Spec §4 (mappings). Extends ADR 0075 and ADR 0179.

## Context

A `date` counts milliseconds, so log lines written within the same one lose their order. OpenSearch's `date_nanos` counts
nanoseconds, from 1970 to 2262-04-11T23:47:16.854775807Z.

## Decision

- **The column holds the nanoseconds since 1970 as an `i64`**, as OpenSearch's does. Queries, sorts, `search_after` and
  `docvalue_fields` use every digit. Two field types share the date code: `moment::Unit` says what a column counts.
- **Aggregations, `field_value_factor`, `random_score` and decay functions read milliseconds**, as in OpenSearch: `Columns::dates`
  shows the column divided, so none of them has code for nanoseconds.
- **`numeric_type`** reads a `date_nanos` as `date`, and a `date` as `date_nanos`, so that indices with either sort together.
- **`search_after` takes a date as text** in the field's format, for `date` fields too. Edgewit refused such a text.

## Checked

Every answer of the compat tests comes from OpenSearch 3.10.1. All 83 named formats write the same nanoseconds as there.

## Consequences

- **Documented divergences:**
  - A decay function works. OpenSearch compares milliseconds with an origin in nanoseconds, so that every document gets a score of 0.
  - A sort of a `date` with `numeric_type: date_nanos` is refused as soon as a segment holds a date before 1970 or after 2262.
    OpenSearch refuses it when such a document matches.
  - `locale` is refused, as on `date`, until ADR 0223. ADR 0203 adds `null_value`.
