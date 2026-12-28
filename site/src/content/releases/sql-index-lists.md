---
version: 28.0.0
---

**Breaking:** `FROM logs-1, logs-2` in SQL reads the documents of both indices, as in OpenSearch; it had [paired](../../guides/sql/#joins) them
