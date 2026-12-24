# 0223. Names of months in a language

Status: accepted. Spec §4 (field types) and §5 (ingest pipelines). Continues ADR 0075, 0179 and 0043.

## Context

`locale` on a `date` field and on the ingest processors `date` and `date_index_name` says in which language `MMM` and `EEEE` are
read and written, and on which day a week starts. Edgewit refused it on fields. The processors took English names whatever it
said, and read a date without a year as one of 1970.

Java takes the names from Unicode's CLDR, and each Java version brings another CLDR: Finnish `helmik.` is what Java 25 writes for
February, and Java 21 has other names for some languages. The OpenSearch 3.10.1 image runs Java 25.

## Decision

- **The names are those of Java 25.** `java_time/locale/Extract.java` asks Java for the months, weekdays, halves of the day and
  first weeks of every locale and writes one file, 36 KB compressed with zlib: 394 rows for 188 languages and 249 countries. The data is
  CLDR 47, under the Unicode licence. A crate such as `icu_datetime` has a newer CLDR and writes other names.
- **A pattern carries its locale.** Inside, the format of a field with one starts with `{fi}`. Mappings, aggregations, `fields`,
  `docvalue_fields` and node messages pass a format as text already, so none of them changed. Error texts leave it out.
- **Without a `locale`, the names are the root's**: `Feb` and `Tue`, for `MMMM` and `EEEE` as well. That is OpenSearch's default for
  fields, `date` processors, date math in index names and snapshot names. `date_index_name` reads English, and writes the root's names.
- **An ingest date without a year is of this year**, and a day past the end of its month is the last day, as in OpenSearch.
- **`locale` can change on a mapped field**, and an update without it sets it back.

## Checked

980 locales with 16 dates in two formats are written alike by both servers. Seven compat tests cover tags, updates, names, weeks and
the processors.

## Consequences

- **Breaking for pipelines:** `MMMM` with `February` needs `"locale": "en"`, names and `AM`/`PM` count only in their own case, dates
  without a year move from 1970 to this year, and with a `timezone` the offset in a text is not used, as in OpenSearch.
- **Documented divergences** (spec §4 and §5):
  - `epoch_millis` and `epoch_second` in a `date` processor read the instant. OpenSearch answers January 1st of this year when there
    is no `timezone`.
  - `date_index_name` refuses a script or an extension in `locale` (`sr-Latn`).
  - A locale with two variants of five letters is refused, as OpenSearch cannot read it back.
  - A malformed `locale` in a mapping update is a 400 (500 in OpenSearch).
  - A bad pattern in a pipeline is refused when the pipeline is stored, not at the first document.
  - A week without its year (`ww-e`) is read as one of this year; OpenSearch refuses the document.
- OpenSearch on another Java version has other names for some languages.
