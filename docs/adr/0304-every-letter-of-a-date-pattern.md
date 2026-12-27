# 0304. Every letter of a date pattern

Status: accepted. Spec §4 (mappings). Builds on ADR 0075 (Java date patterns) and ADR 0223 (`locale`).

## Context

ADR 0075 read the letters that logs use most. A pattern with an era, a quarter, a zone's name (`VV`, `z`), a localized
offset (`O`, `ZZZZ`) or a clock from 1 to 24 (`k`) was a 400 that named Edgewit. Dates that contradict themselves, such
as `2024-07-05 Mon`, were read, and OpenSearch refuses some of them. We compared 2,082 pairs of a pattern and a text
with OpenSearch 3.10.1, each as a document's date and as the upper end of a range.

## Decision

- **Every letter but `B`, `v` and `zzzz` is read and written.** Those three need long names of zones and of parts of
  the day, and stay a 400 that names Edgewit.
- **The parts of a date are put together by Java's own rules**, step by step as `java.time.format.Parsed` does: first
  the date from the parts that decide it, then every other part must agree with it. `uuuu-MM-dd E` refuses
  `2024-07-05 Mon`. With `y` and no era Java forms no date of its own and OpenSearch
  takes year, month and day alone, so `yyyy-MM-dd E` still reads that text.
- **Zones by id are those of the time zone database**, in their exact case, as `VV` has them in Java. A zone wins over
  an offset beside it. A local time that a clock change skips moves on by what it skips, and one that comes twice is
  the earlier. The ingest processors `date` and `date_index_name` do the same with their `timezone`; until now they
  took the first instant after the gap.
- **`z` reads ids and short names in the root locale and in English.** Java's names of the other languages would add
  several hundred kilobytes for a form that no log writes. There a pattern with `z` is refused.
- **Java's oddities stay**, because documents that OpenSearch reads must mean the same instant here: `BST` is a zone
  of Java's list and not British summer time, and `GMT-1:75` is an offset.
- **Names come from Java 25 as before.** Eras, quarters, and the narrow and standalone forms of months and weekdays
  join the table of 413 locales, which grows from 35 to 61 KB.

## Consequences

- A document whose date contradicts itself is now refused, so this ships in a major version. Documents on disk keep
  the dates they were indexed with.
- The two lists, `java_time/read.json` and `java_time/write.json`, are held against OpenSearch by the compatibility
  tests and against Edgewit by the unit tests.
- **Documented divergences:** `z` writes a zone as an offset (`GMT+03:00`) where Java writes a name such as `EEST`; a
  search with `time_zone: UTC` writes `Z` for `VV`; ids that start with `SystemV/` are unknown.
