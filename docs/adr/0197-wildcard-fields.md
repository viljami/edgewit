# 0197. `wildcard` fields

Status: accepted. Spec §4 (mappings).

## Context

OpenSearch's `wildcard` field indexes the three-letter pieces of a value, so that `*error*` need not read every distinct value of the
field. It then checks the candidates against doc values or `_source`.

## Decision

- **A `wildcard` field is a `keyword` field with another name.** Edgewit answers a pattern from the field's sorted distinct values on a
  shard, for either type, and has no index of pieces. The name is a marker in the field's options, as that of `nested` is, and
  `Mappings::type_name` reads it for `GET`, `_field_caps` and errors.
- **It takes OpenSearch's parameters**: `ignore_above`, `normalizer` and `doc_values`, which `GET` always shows. `index` and `store` are
  accepted and mean nothing, as in OpenSearch.
- **It does what `keyword` does where OpenSearch 3.10.1 does not.** There, a `range` is a 400 that says `TODO`, `fuzzy` and `collapse`
  are refused, and `cardinality` and `terms` count wrong. Copying a fault would help nobody, so ranges, fuzzy queries, `collapse`,
  highlighting and exact counts work.

## Checked

Every answer of the compat tests comes from OpenSearch 3.10.1: 33 queries on five fields, ten mappings, eight updates, sorts and doc
values. 544 answers were compared by hand; those that differ are named here.

## Consequences

- A pattern with a `*` in front reads every distinct value of the field, as on `keyword`. An index of pieces can come later without a
  change of the mapping, behind a reindex.
- **Documented divergences**, besides what works only here:
  - Some errors name the type `[keyword]`.
  - An unknown `normalizer` is a 400, where OpenSearch ignores it.
  - An empty term finds the documents with an empty value.
  - `match_bool_prefix` takes its last word as a prefix, and a `*` in a `prefix` is a letter.
  - `null_value`, `fields`, `copy_to`, `meta`, `similarity`, `index_options` and `boost` are refused.
  - `_validate` and `_explain` show the query of a `keyword`.
