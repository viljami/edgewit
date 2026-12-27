# 0075. Java date patterns in mappings

Status: accepted; every built-in name is read since ADR 0179, and nearly every letter since ADR 0304. Spec §4 (mappings). Builds on ADR 0008 (range `format`) and ADR 0042 (the ingest `date`
processor). First milestone of "mappings that tune themselves": date patterns, then `date_detection`,
`dynamic_date_formats` and `numeric_detection`, then dynamic templates.

## Context

A date field's `format` took five built-in names only; any Java pattern such as `yyyy/MM/dd HH:mm:ss` was refused
with a 400. Log shippers and hand-written mappings use patterns all the time, and OpenSearch's default
`dynamic_date_formats` itself contains one (`yyyy/MM/dd HH:mm:ss Z||yyyy/MM/dd Z`), so the next milestone needs them
too. Edgewit already had two pattern readers: a small one for range queries and a fuller one for the ingest
processors.

## Decision

- **One reader**, `edgewit_core::java_time` (moved out of `ingest`), for mappings, queries, aggregations, `fields`
  and the ingest processors. It follows `java.time`'s `DateTimeFormatter` as OpenSearch 3.10.1 uses it, checked
  against that version: a single letter reads a number of any width, a doubled one exactly two digits; `yyyy` exactly
  four digits, `yy` 2000–2099; adjacent numbers share a run of digits (`yyyyMMdd`); `[optional]` sections; offsets
  `Z`, `ZZZZZ`, `X`–`XXX` and `x`–`xxx` exactly as Java reads and writes them; a missing year is 1970.
- **Two name styles.** Mappings use OpenSearch's `Locale.ROOT`: month and day names are three letters even for
  `MMMM`, and names and `AM`/`PM` must match their case. The ingest processors keep `Locale.ENGLISH` (whole names,
  any case), as before.
- **OpenSearch's quirks are kept**: `h` without `a` reads the hour but gives no time of day, and a day name is not
  checked against the date.
- **Refusals follow OpenSearch.** A pattern Java refuses answers OpenSearch's `illegal_argument_exception` ("Error
  parsing [format] on field [d]: Invalid format: [yyyy-bb]: Unknown pattern letter: b"; on index creation wrapped in
  `mapper_parsing_exception` as OpenSearch wraps it), as do an empty `format` and an empty `||` part. A pattern Java
  accepts with a letter Edgewit does not read (eras, quarters, week-based years, zone names, narrow names), and a
  built-in name other than the five, keeps Edgewit's `mapper_parsing_exception` "date format [..] on field [..] is
  not supported by Edgewit". The built-in names are OpenSearch's `FormatNames`, so `basic_date` is never read as a
  pattern.
- The legacy `8` prefix is accepted and ignored, as OpenSearch does.

## Consequences

- Fields with custom patterns can be created, indexed, searched with `range`, aggregated (`value_as_string`,
  `key_as_string`) and fetched with `fields`, in OpenSearch's text.
- The ingest processors read single letters and offsets more strictly than before, as Java does: `X` writes `+02`
  rather than `+0200` when the minutes are zero.
- Still refused: built-in names beyond the five, zone ids (`VV`, `z`), localized offsets (`ZZZZ`, `O`), and `locale` (read since ADR 0223)
  on a field.
