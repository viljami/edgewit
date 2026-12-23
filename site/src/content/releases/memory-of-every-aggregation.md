---
version: vNEXT
---

Fix: one search with a `range`, `filters`, `percentiles` or `geo_bounds` inside a large `terms`, or a `terms` on `nested`
objects inside a `range`, could take a node with 512 MB down. It now gets OpenSearch's 429 `circuit_breaking_exception`
