---
version: 13.0.0
---

On 100,000 documents, a `range` query on an `ip` or `keyword` field takes 11 ms, before over 550. `cardinality` of a `keyword` with 110,000 values goes from 1,700 ms to 56, and `terms` from 263 to 103. 100 ranges inside 100 ranges go from 12.3 s to 0.3. An aggregation that a `wildcard` or `flat_object` field cannot have names the type of the field in its error, as in OpenSearch
