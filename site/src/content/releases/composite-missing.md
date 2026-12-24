---
version: 15.2.0
---

`missing_bucket` and `missing_order` in a `composite` aggregation give the documents without a value a bucket with the key `null`. Before, Edgewit left
them out
