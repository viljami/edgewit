---
version: 21.1.0
---

SQL's `GROUP BY` and PPL's `stats` [count towards the memory limit of searches](../../guides/sql/#groups): one with too many groups is a 429 instead of a risk for the node
