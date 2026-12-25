# 0254. The `format` of a search

Status: accepted. Spec §5. Amends ADR 0176 and ADR 0178.

## Context

`docvalue_fields` refused a `format` on a number, and showed a field once however often a search named it. A date `format` that no date has, such as `dd.mm.yyyy hh:mm tt`, was ignored: a `range`
compared, and an aggregation showed, in the format of the mapping. OpenSearch 3.10.1 answers a 400.

## Decision

- **`docvalue_fields` shows numbers as a Java `DecimalFormat` pattern does**, with the code of the aggregations (`aggs::decimal`, ADR 0156). A `long` keeps all its digits, in percent too.
- **A field named twice shows both lists**, one after the other. `fields` shows it once, as the last one says.
- **A `float` shows the double that its 32 bits stand for** (`0.10000000149011612`), as OpenSearch reads it from the column. `fields` shows `0.1`.
- **One check for the date `format`s of requests** (`date_format::check_given`). A `range` query reads its `format` before it looks at the field, so numbers and unmapped fields refuse it too; an aggregation
  checks it for dates, `date_histogram`, `auto_date_histogram` and `date_range`; `docvalue_fields` and `fields` when the first hit is shown.
- **`docvalue_fields` on `_doc_count` is a 400**, with a `format` or without.

## Where Edgewit differs

- A pattern that OpenSearch reads and Edgewit does not is a 400 that names Edgewit. Until now it was ignored.
- `fields` with a `format` on a range of numbers is a 400; OpenSearch fails with a 500 (`null_pointer_exception`).
- A `terms` aggregation with `value_type: date` on an unmapped field does not check its `format`.
