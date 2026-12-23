# 0176. `half_float` and `scaled_float` are indexed as the numbers they round to

Status: accepted. Spec §4 (field types). Builds on ADR 0008 (numbers in columns).

## Context

Two of OpenSearch's number types keep fewer digits than they are given. `half_float` has 16 bits: 79.99 becomes 80.
`scaled_float` stores a whole number of steps, `value × scaling_factor` rounded, which suits prices and percentages. Metricbeat's
template uses `scaled_float` and Logstash's `half_float`. Edgewit refused both types, and with them the whole template.

OpenSearch shows the rounding in some places and not in others, and the two types differ.

## Decision

- **The column holds an `f64`: what OpenSearch's doc values give back.** Sorts, aggregations, `collapse`, `slice` and
  function scores read it as they read any `double`, without code of their own. A step count in an `i64` would be smaller for
  some data, but every reader would have to know the factor.
- **`decimal` has all the arithmetic**: `half` rounds to 11 bits, ties to even, and `Factor` counts steps as Java's `Math.round`
  does, with ties up.
- **A query rounds as OpenSearch does.** `term` and `terms` round their value for both types. A range rounds its ends for a
  `scaled_float`, and leaves those of a `half_float` alone. So `gte: 0.1` does not find a `half_float` of 0.1, which is
  0.09998.
- **Doc values and `fields` show two numbers.** A `half_float` of 79.99 is 80 in `docvalue_fields` and 79.99 in `fields`; a
  `scaled_float` is multiplied by `1 / scaling_factor` in one and divided in the other, which can differ in the last digit.
- **The factor is part of the type** (`FieldType::ScaledFloat`), so a changed `scaling_factor` is OpenSearch's error.
- **`scaled_float` skips bad values in silence**, as in OpenSearch: with `ignore_malformed` no `_ignored` names the field, and an
  object is refused all the same.

## Consequences

- Nothing changes on disk for other fields. In a cluster, upgrade every node before mapping either type: an older node does not
  know them.
- **Documented divergences:** `collapse`, `search_after` and the decay functions work on a `scaled_float`, where OpenSearch
  refuses or fails. A `format` in `docvalue_fields` is refused, as for every number type. ADR 0203 adds `coerce` and `null_value`.
