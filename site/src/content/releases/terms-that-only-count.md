---
version: 20.2.1
---

[`terms` inside another aggregation](../../guides/slow-searches/#buckets-in-buckets) counts first and makes only the buckets that it shows: 1,000 keywords in each of 1,000 numbers take 65 ms for a million documents instead of 681
