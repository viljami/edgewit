---
version: 16.0.0
---

**Breaking:** queries no longer find documents by the real value of a [masked field](../../guides/users-and-roles/#field-masking), as in OpenSearch: [Upgrading to 16.0](../../project/upgrading-to-16/). A user could find out a masked value with 20
`range` queries. Aggregations such as `terms` and `composite`, sorts, and `GROUP BY` and `ORDER BY` in SQL work on masked `keyword` fields and have the masks; they were refused
