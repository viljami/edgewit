---
version: 20.2.1
---

[Wide joins](../../guides/parents-and-children/#join-or-nested) in half the time: a `has_parent` that 800,000 children match takes 21 ms instead of 54, and a `parent` aggregation in 1,000 buckets 97 instead of 185. A filter that 800,000 documents match is counted in 3 ms instead of 24
