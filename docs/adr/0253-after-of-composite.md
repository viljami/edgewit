# 0253. What `after` of a `composite` means

Status: accepted. Spec §5. Amends ADR 0035 and ADR 0244.

## Context

A client pages through a `composite` with the `after_key` of the page before. Edgewit compared the values of `after` with the keys as JSON shows them. Of the 187 pairs of a source and a value that we
compared, 174 differed from OpenSearch 3.10.1: a value that a source cannot read started the first page again, or ended the pages early. A client that sends `"true"` for a boolean read the
first page for ever. A `date_histogram` with `format: dd.MM.yyyy` came in the order of its letters, `01.02.` before `31.01.`

## Decision

- **Each source reads its value once, before the shard searches** (`aggs::composite::after`): a text for a keyword, an address, `true` or `false` also as text, a whole number, a number, a date in the
  `format` of the source, with date math. The page is then cut among values of one type.
- **What a source cannot read is OpenSearch's 400**, for a list and an object too.
- **Dates order as dates**, and show in their format.

## Where Edgewit differs

- When the format shows several days as the same text (`yyyy`), the next page starts after all of them. OpenSearch starts at the first of them again, so its pages never end.
- With a single source on a date, OpenSearch 3.10.1 fails with an `array_index_out_of_bounds_exception` (500) when nothing comes after `after`, and with `order: desc` it gives the days before it again.
  Edgewit gives an empty page, and the next days.
- A `binary` field takes any text; OpenSearch wants Base64.
