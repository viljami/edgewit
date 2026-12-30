---
version: 37.1.0
---

`moving_avg` has the models `holt` and `holt_winters`, `minimize`, and `predict`, which adds [the buckets to come](../../guides/aggregations/#the-week-to-come). Pipelines over a histogram with `"keyed": true` go through its buckets by key, 20 before 100, instead of by the text of the key
