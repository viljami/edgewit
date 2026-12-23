---
version: 7.13.0
---

In a cluster, ingest pipelines run before a document is routed: they may set `_index`, `_id` and `_routing`, so [`date_index_name`](../../guides/ingestion/) fills daily indices there too
