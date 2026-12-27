---
version: 19.19.0
---

[A refused query](../../guides/how-a-query-is-read/#a-query-that-is-refused) names its cause in OpenSearch's words, in searches and in `_validate/query`: 391 of 453 invalid queries now have the same error to the letter. `geo_distance` takes `unit` and `bool` a clause that is `null`; both were refused
