---
version: 36.2.2
---

What a [`scripted_metric`](../../guides/scripts/#compute-over-many-documents) keeps counts in full towards `indices.breaker.request.limit`, which is a part of half the memory that the process may have (`ulimit`, `LimitDATA=`) if that is less than the machine's; `script_score` and `function_score` stop at the `timeout` of a search
