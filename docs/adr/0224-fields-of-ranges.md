# 0224. Fields of ranges

Status: accepted. Spec §4 (field types) and §5 (queries). Continues ADR 0112 and 0197.

## Context

OpenSearch has six field types whose values are ranges: `integer_range`, `long_range`, `float_range`, `double_range`, `date_range` and
`ip_range`. A booking has the time it lasts, a price list the quantities a price holds for, a firewall rule the addresses it is
about. A query then asks which ranges meet a value or another range. Edgewit refused the types.

Lucene finds them with a tree of points in 2 to 32 dimensions. tantivy has no such tree.

## Decision

- **A range is two ends, both in it.** `gt` and `lt` move to the next value when the document is read: 1 for whole numbers and dates,
  the next `f32` or `f64`, the next address. This is what OpenSearch does, and its limits come with it: `"gt": 2147483647` in an
  `integer_range` goes round to the least number.
- **A document's ranges are one keyword.** Each end is written as 16 hexadecimal digits (32 for an address) that sort as the ends do.
  The ranges of a document are sorted, each once, and written after another; past 64,000 bytes
  (2,000 ranges, or 1,000 of addresses) a second keyword starts, because tantivy cuts longer values. The format on disk is that of a
  `keyword`.
- **A query reads the dictionary of each segment**, tests every distinct value, and stops at the first that starts after the end of
  the query. The documents of the values that hold come from the column. No side structure is written.
- **`relation` is read by `range` on every field**, and counts on ranges alone. `term`, `terms` and `match` ask for the ranges with a value in
  them.
- **Aggregations that count take ranges**: `value_count`, `cardinality` and `missing`. `histogram` and `date_histogram` follow in a step
  of their own.

## Checked

28 compat tests: parameters, updates, 76 kinds of documents, 45 ranges in each relation, 38 other queries, aggregations and the texts of
`_validate/query`. One million documents with distinct ranges, release build, one shard, fastest of five:

| Query | Edgewit | OpenSearch |
|---|---|---|
| 1,046 ranges near the start | 3 ms | 2 ms |
| 1,072 ranges in the middle | 22 ms | 1 ms |
| 56 ranges around a value near the end | 34 ms | 1 ms |
| 999,956 ranges within one | 44 ms | 8 ms |

## Consequences

- Time grows with the number of distinct ranges that start before the end of the query. A tree in columns of its own could come
  later without a change for clients; it needs another format on disk.
- `include_lower` and `include_upper` with `from` and `to` are read on every field. They had been taken and ignored.
- **Documented divergences** (spec §4):
  - Sorting on ranges is refused. OpenSearch sorts an `integer_range` by the bytes that it stores and fails on the others.
  - `docvalue_fields` is refused. OpenSearch shows bytes, or fails.
  - `fields` leaves out an end that is `null`, and values that `ignore_malformed` skipped. OpenSearch fails.
  - `"NaN"` as an end of an `integer_range` is refused. OpenSearch reads 0.
  - `value_count` and `cardinality` count a document with more than 2,000 ranges once for every 2,000. OpenSearch counts it once.
  - IPv6 addresses with a zone (`fe80::1%eth0`) are refused.
  - `histogram` and `date_histogram` on ranges are refused.
