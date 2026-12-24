---
version: 14.10.0
---

A [`function_score`](../../reference/compatibility/) scores only the documents that the search takes. Beside a `filter`, a `field_value_factor`
no longer answers 500 because of a document that the filter leaves out and that has no value
