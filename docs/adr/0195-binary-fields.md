# 0195. `binary` fields

Status: accepted. Spec §4 (mappings).

## Context

A `binary` field holds Base64 text: a thumbnail, a hash, a signed blob. OpenSearch keeps it in `_source` and indexes nothing of it
unless the mapping asks for `store` or `doc_values`. Edgewit refused the type, and with it every template that has one.

## Decision

- **Nothing is checked or indexed by default**, as in OpenSearch: such a field takes any value but an object, and costs only its bytes
  in `_source`.
- **With `store` or `doc_values`, the value must be Base64** and is indexed as a keyword: its Base64 without padding, which is what
  OpenSearch shows for doc values. `exists` finds it, `docvalue_fields` shows it in the order of the bytes, and `terms`, `cardinality`,
  `value_count` and `missing` count it. All other queries are OpenSearch's 400, "Binary fields do not support searching".
- **`FieldType::Binary` has whether the field is kept**, and its two parameters are the `index` and `doc_values` options every field has.
  What asks whether a field can be searched or read by document needs no case for it.

## Checked

Every answer of the compat tests comes from OpenSearch 3.10.1: 18 tests over mappings, updates, documents, queries, aggregations,
`fields` and `docvalue_fields`.

## Consequences

- **Documented divergences:**
  - The 400 for a text that is not Base64 previews the whole value and has no `caused_by`.
  - `terms` buckets with equal counts are ordered by their Base64, not their bytes.
  - `stored_fields` does not show the values that `store` keeps. `fields` and `_source` do.
  - `fields` was refused until ADR 0204. ADR 0203 adds `copy_to` and `meta`.
