---
version: 21.0.0
---

[`value_type`](../../guides/aggregations/#numbers-as-text-and-fields-that-are-not-there) in every aggregation, with what OpenSearch 3.10.1 answers: numbers counted as text, `missing` on fields that are not there, a 400 for a type that does not fit; a metric without a number is `"NaN"` or `"Infinity"`, and `multi_terms` shows booleans as booleans ([upgrading to 21.0](../../project/upgrading-to-21/))
