# 0018. A rollup target's timestamp field is its `date_histogram` dimension

Status: accepted (#146). Spec §4 (data retention), §5 (index rollups).

## Context

Ruuvi Home Lite keeps hourly summaries in a rollup target index and wants old ones to expire, like the readings do
with `index.data.retention` (ADR 0012). The target maps the time dimension as `<field>.date_histogram`, retention
needed a top-level date field, and `index.timestamp_field` is fixed at creation, which the job does itself. So no
retention could be set on a target. Separately, the target's date field does not keep the source field's `format`;
the 3.10.1 oracle does the same (a `range` with epoch seconds on its rollup index is read as epoch milliseconds).

## Decision

- `index.timestamp_field` may name an object's field with a dotted path (`timestamp.date_histogram`); retention reads
  it from the `_fields` column of that path, as it does a top-level field.
- A rollup job creates its target with `timestamp_field` set to its `date_histogram` dimension's
  `<field>.date_histogram`. A client sets `index.data.retention` on the target whenever it wants, and summaries expire
  by their bucket's start.
- The date format is not carried over: Edgewit matches the oracle, and the spec says to send `format` with a `range`.

## Consequences

The target shows `index.timestamp_field` in its settings, which OpenSearch's targets do not have; it is an Edgewit
addition like the setting itself. Targets created before this change keep no timestamp field and still refuse
retention; recreating the job's target gives it one.
