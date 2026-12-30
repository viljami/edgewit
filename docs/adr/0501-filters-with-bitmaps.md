# 0501: Filters with bitmaps

- Date: 2026-12-30
- Extends: [ADR 0251](0251-distance-feature-and-terms-lookup.md), which refused `"value_type": "bitmap"`

## Context

A `terms` query takes 65,536 values. For more, such as the products that a customer owns, OpenSearch takes a Roaring bitmap in Base64 as the only value, from the request or from a stored field.

## Decision

- **A crate of its own, `edgewit-bitmap`,** reads the portable format. The crate `roaring` would bring two more for vector instructions and does more than reading; the format is 150 lines. Every
  length in it comes from the request, so nothing is set aside before its bytes are there. Its tests have bitmaps that `RoaringBitmap` for Java wrote.
- **Up to 1,024 numbers are looked up in the index,** and for more the column of the field is read and each value asked for in the bitmap.
- **The bytes stay as they came until a shard is searched,** as the type of the field says whether the numbers have 32 or 64 bits.
- **`"store": true` in a lookup says that the value is a bitmap,** as in OpenSearch, which gets a text from the `_source` and refuses it as a number. Edgewit reads the `_source` either way.

## Differences that stay

- A bitmap with numbers below 0 finds them. OpenSearch finds nothing at all with such a bitmap, unless the field has no `doc_values`: it takes the numbers for unsigned ones and the values for signed ones.
- A lookup with `"store": true` finds the bitmap of a field that is not stored too, and a `keyword`. OpenSearch answers with a 500 for the one and a 400 for the other.
- A document without a bitmap, or without the field, finds nothing, as with other lookups. OpenSearch answers with a 500. Several bitmaps in a document are a 400 instead of a 500.
- On a field without numbers, such as a `date`, the error does not show where Java has the bytes in memory.

## Consequences

- Of the parameters of `terms`, none is left out.
