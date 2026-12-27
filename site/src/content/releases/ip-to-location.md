---
version: 25.7.0
---

The ingest processor `ip2geo` and its datasources: [the cluster fetches a database of places by IP address](../../guides/ingestion/#places-that-stay-up-to-date), spreads it over the nodes and reads it again every few days. A database can be your own
