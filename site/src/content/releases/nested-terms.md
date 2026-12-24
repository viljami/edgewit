---
version: 11.0.0
---

Fix: a [`nested` query](../../guides/mappings/) with `terms`, `prefix`, `wildcard`, `regexp` or `ids` stopped the node when
no document could match. It now finds nothing, as in OpenSearch
