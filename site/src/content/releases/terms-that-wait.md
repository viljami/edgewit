---
version: 20.3.0
---

[`terms` with many values](../../guides/slow-searches/#buckets-in-buckets) collects what is inside only for the buckets that it shows: a `cardinality` in the top 10 of 1,000 keywords takes 12 ms for a million documents instead of 324, and `terms` three deep 17 ms instead of 1,322
