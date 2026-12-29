---
version: 34.0.0
---

`_delete_by_query`, `_update_by_query` and `_reindex` obey the whole search: [`sort` with `max_docs`](../../guides/ingestion/#only-some-of-the-matches) takes the first of an order, and `slice`, `min_score`, `post_filter`, `terminate_after` and `timeout` count. In a cluster `max_docs` holds for all nodes together
