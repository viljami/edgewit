---
version: 15.0.0
---

SQL's `GROUP BY`, `HAVING` and aggregates and PPL's `stats` take [expressions](../../guides/sql/#groups), such as `sum(bytes) / count(*)` by `year(ts)`.
`FILTER(WHERE …)`, percentiles, variances and deviations are new, and in PPL `span(ts, 1h)`, `median`, `first`, `last`, `list` and `values`
