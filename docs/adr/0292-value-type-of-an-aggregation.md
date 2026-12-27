# 0292. `value_type` of an aggregation, and results that JSON has no number for

Status: accepted. Spec §5 (aggregations). Follows ADR 0156 and 0254.

## Context

Clients and dashboards may send `value_type` (or `valueType`) with an aggregation, to say what its values are. Edgewit took it in `terms` and `weighted_avg` alone, without effect, and refused it elsewhere as unknown. OpenSearch 3.10.1 takes it in every aggregation on values, and it changes answers:

- on a field that the index does not have it says how `missing` is read: `"missing": "5"` is the number 5 with `long` and an error with `boolean`;
- `string` or `ip` on a number makes `terms` count its texts, so the keys are `"10"`, `"40"`, `"5"` in the order of text, and `include` takes a regular expression;
- `string` or `ip` in an aggregation that needs numbers, and a numeric type on a `keyword` or `ip`, are a 400.

Comparing 202 requests showed two more differences. A metric that JSON has no number for is a text in OpenSearch: `"NaN"` for the sampling variance of a single value, which Edgewit gave as `0.0`, and `"Infinity"` for a sum above the greatest double, where Edgewit had `null`. `multi_terms` shows a boolean as `true`, not as `"true"`.

## Decision

- **One type.** `aggs::value_type::ValueType` keeps the five kinds of names that differ: numbers, `date`, `boolean`, `string` and `ip`. `Plan` asks it once per aggregation and index what the values are read as, before anything else looks at the field.
- **`Typed::Written`** are numbers read as Java writes them. Everything that works on the words of a `keyword` works on them.
- **Errors in OpenSearch's words**, whole.
- **Major version.** `terms` with a type that does not fit the field used to answer, and its keys change with `string`. ADR 0104 allows no parameter without effect, unless OpenSearch does the same: `multi_terms` passes over a name that it does not know in both.

One list of requests and answers holds both servers in the compat tests, and Edgewit alone in its unit tests.

## Consequences

- Nothing changes on disk or between nodes, nor for a request without `value_type`, but for the texts in place of `0.0` and `null`.
- **Documented divergences.** `string` on a `date`, a `boolean`, an `unsigned_long`, or with a `format` is a 500 without a reason in OpenSearch and a 400 that names the field in Edgewit. On a `geo_point` or a range, OpenSearch counts the stored bytes as text; Edgewit says that the aggregation does not support the field. In a `composite`, OpenSearch shows dates and booleans differently as soon as a `value_type` is there; Edgewit shows them as always. An unknown name in a `composite` source is named, where OpenSearch says `[userValueTypeHint] must not be null`.
