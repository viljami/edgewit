---
version: 14.12.0
---

SQL's `WHERE` and `ORDER BY` and PPL's `where` take [expressions](../../guides/sql/#conditions-and-orders), such as `year(ts) = 2024`. `DISTINCT`, index
aliases (`e.host`) and columns by alias or place work. `ts <= '2024-01-31'` ends at the start of that day, as in OpenSearch; it was the whole day before
