---
version: 11.0.0
---

Security fix: a compressed request of 400 KB to the [endpoints for metrics](../../guides/metrics/) could stop a node. A data point has
at most 256 KiB now, and what a request unpacks to counts towards `indexing_pressure.memory.limit` as it grows
