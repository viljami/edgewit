---
version: vNEXT
---

`_delete_by_query` and `_update_by_query` with `refresh=true` refresh the replicas too: a search on a replica could still find deleted documents
