# 0204. Multi-fields on every field type

Status: accepted. Spec §4 (mappings). Continues ADRs 0011 and 0203.

## Context

`fields` indexes a value once more as another type. Edgewit had it on `text` only. OpenSearch takes it on every type but objects and
`flat_object`, and mappings use it for a `keyword` that is searched by its words, or a number that is searched by its first digits.

## Decision

- **`FieldType::Multi` holds a field and its multi-fields.** `fields::lookup` answers with the field itself, so that queries, sorts,
  aggregations and SQL need no code for it. `text` keeps its multi-fields where they were, and catalogs from older releases stay as
  they are.
- **A multi-field reads the value as it was sent**, one item of a list at a time, also when the field itself skips it. A `null`
  gives the multi-field's own `null_value`.
- **Three types give something else, as in OpenSearch.** A `geo_point` gives its geohash of 12 letters, and a list of points one text
  with all of them. A `completion` field gives its texts. A `geo_shape` gives nothing.
- **An update adds multi-fields and removes none.** Documents that are there have no value in a new one until they are written again.

## Checked

19 compat tests on OpenSearch 3.10.1 cover 14 types with 51 values, 15 mappings, 7 updates and 10 searches.

## Consequences

- A node of an older release cannot read a mapping with `fields` outside `text`, so every node of a cluster is upgraded first.
- **Documented divergences** (spec §4):
  - `flat_object` in `fields` is refused. OpenSearch takes it, and then refuses every document with a value there.
  - The `fields` of a search show a multi-field of a multi-field, and OpenSearch shows nothing for it.
  - A `double` in a `float` or `half_float` field has the number as it was sent, and a `long` there has its whole part. OpenSearch
    rounds the first to a `float` and leaves out the second.
  - A `geo_point` in the `fields` of a `geo_point` or a `completion` field has the point, and OpenSearch skips it. `_ignored` also
    names the numbers that cannot read a geohash or a text to complete.
