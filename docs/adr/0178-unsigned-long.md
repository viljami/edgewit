# 0178. `unsigned_long` is compared as a whole number everywhere

Status: accepted. Spec §4 (field types). Builds on ADR 0008 (numbers in columns).

## Context

`unsigned_long` holds whole numbers from 0 to 2^64 - 1: byte counters, hashes, snowflake ids. Half of them do not fit an `i64`, and
an `f64` cannot tell 18446744073709551614 from 18446744073709551615. OpenSearch keeps the 64 bits and reads them as signed in some
places, so a few of its answers are wrong: `lt: 18446744073709551615` finds nothing, and a sort with `numeric_type: long` puts
2^63 before 0.

## Decision

- **The value is stored and indexed as a `u64`.** Tantivy has the type, and its order is the order of the numbers.
- **A segment may hold the column as `i64`**, because Tantivy picks the narrowest type that fits the values. So every reader compares
  by value: `Num::Big` is a whole number above `i64::MAX`, and only those. One number has one form, and sorts, buckets and composite
  pages from two segments or two nodes agree.
- **`unsigned` reads values** as Java's `BigDecimal` does: `42.7` is cut to 42 in a document, and in a query `term: 42.5` finds
  nothing while `gte: 42.5` starts at 43.
- **Where OpenSearch reads the bits as signed, Edgewit goes by the number.** Copying an order that puts 2^63 before 0 would help nobody.

## Consequences

- Composite pages also tell large `long` keys apart now. They were compared as `f64`, which took 9007199254740992 and
  9007199254740993 for one key.
- Nothing changes on disk for other fields. In a cluster, upgrade every node before mapping the type: an older node does not know it.
- The divergences are listed in the spec.
