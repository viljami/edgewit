---
version: 25.3.0
---

`requests_per_second` [slows down](../../guides/ingestion/#copy-and-rewrite-gently) `_reindex`, `_update_by_query` and `_delete_by_query`, on one node or shared by many, and `_rethrottle` changes the rate while the job runs. Before, the parameter was taken and ignored. `scroll_size` is the size of a batch, and `DELETE /_tasks/{id}` forgets a result
